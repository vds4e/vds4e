//! Device package packaging, unpacking, and verification.

use std::{
    fs,
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use vds_core::device_package::DevicePackage;

use crate::sha256::sha256_file;

/// Largest compressed or extracted package, matching the server's import limit.
pub const MAX_PACKAGE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PACKAGE_ENTRIES: usize = 1_024;

/// Packs a device package directory into a reproducible `.tar.gz` archive.
///
/// # Errors
/// Returns an error if package validation fails, the `tar` command fails,
/// or the output cannot be written.
pub fn pack_device_package(package_dir: &Path, output: Option<&Path>) -> Result<PathBuf, String> {
    if !package_dir.exists() {
        return Err(format!(
            "package directory '{}' does not exist",
            package_dir.display()
        ));
    }

    let loaded = DevicePackage::load(package_dir).map_err(|err| {
        format!(
            "invalid device package at '{}': {err}",
            package_dir.display()
        )
    })?;
    let manifest = loaded.manifest();
    let archive_name = format!(
        "{}-{}.tar.gz",
        manifest.metadata.id, manifest.metadata.version
    );

    let output_path = match output {
        Some(path) => {
            if path.is_dir() {
                path.join(archive_name)
            } else {
                path.to_path_buf()
            }
        }
        None => PathBuf::from(archive_name),
    };

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| {
            format!(
                "failed to create destination directory '{}': {err}",
                parent.display()
            )
        })?;
    }

    let status = Command::new("tar")
        .args(["--sort=name", "--mtime=@0", "--owner=0", "--group=0"])
        .args(["--numeric-owner", "--mode=u=rwX,go=rX"])
        .args(["-I", "gzip -n", "-cf"])
        .arg(&output_path)
        .arg("-C")
        .arg(package_dir)
        .arg(".")
        .status()
        .map_err(|err| format!("failed to execute tar command: {err}"))?;

    if !status.success() {
        return Err(format!(
            "tar command failed with exit status {:?}",
            status.code()
        ));
    }

    let checksum = sha256_file(&output_path)?;
    let metadata = fs::metadata(&output_path)
        .map_err(|err| format!("failed to inspect archive metadata: {err}"))?;

    println!(
        "packed {} ({} bytes, sha256: {})",
        output_path.display(),
        metadata.len(),
        checksum
    );
    Ok(output_path)
}

/// Unpacks a `.tar.gz` device package archive into a target directory.
///
/// # Errors
/// Returns an error if the archive cannot be read, tar extraction fails,
/// or the extracted directory is not a valid device package.
pub fn unpack_device_package(archive_path: &Path, output_dir: &Path) -> Result<PathBuf, String> {
    if !archive_path.exists() {
        return Err(format!(
            "package archive '{}' does not exist",
            archive_path.display()
        ));
    }

    extract_device_package(archive_path, output_dir)?;

    let loaded = DevicePackage::load(output_dir).map_err(|err| {
        format!(
            "unpacked contents in '{}' do not form a valid device package: {err}",
            output_dir.display()
        )
    })?;

    println!(
        "unpacked and verified {}: {} {}",
        output_dir.display(),
        loaded.manifest().metadata.id,
        loaded.manifest().metadata.version
    );

    Ok(output_dir.to_path_buf())
}

/// Extracts an archive into a directory, within the size and file-type limits.
///
/// # Errors
/// Returns an error if the archive cannot be extracted or breaks a limit.
pub fn extract_device_package(archive_path: &Path, output_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(output_dir).map_err(|err| {
        format!(
            "failed to create target directory '{}': {err}",
            output_dir.display()
        )
    })?;
    extract_bounded(archive_path, output_dir, MAX_PACKAGE_BYTES)?;
    let mut entries = 0;
    reject_special_files(output_dir, &mut entries)
}

/// Extracts an archive while refusing to expand past `max_bytes`.
fn extract_bounded(archive: &Path, output: &Path, max_bytes: u64) -> Result<(), String> {
    let failed = |err: io::Error| format!("failed to extract '{}': {err}", archive.display());
    let mut gzip = Command::new("gzip")
        .arg("-dc")
        .stdin(fs::File::open(archive).map_err(failed)?)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut tar = Command::new("tar")
        .args(["--no-same-owner", "--no-same-permissions", "-xf", "-", "-C"])
        .arg(output)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut source = gzip
        .stdout
        .take()
        .ok_or_else(|| failed(io::Error::other("pipe is unavailable")))?;
    let mut sink = tar
        .stdin
        .take()
        .ok_or_else(|| failed(io::Error::other("pipe is unavailable")))?;
    let mut buf = [0_u8; 8192];
    let mut total = 0_u64;
    let mut sink_open = true;
    let mut copy_err = None;
    loop {
        match source.read(&mut buf) {
            Ok(0) => break,
            Ok(read) => {
                total = total.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
                if total > max_bytes {
                    break;
                }
                if sink_open && let Err(err) = sink.write_all(&buf[..read]) {
                    if err.kind() == io::ErrorKind::BrokenPipe {
                        // GNU tar stops reading at its EOF marker before trailing padding.
                        sink_open = false;
                    } else {
                        copy_err = Some(err);
                        break;
                    }
                }
            }
            Err(err) => {
                copy_err = Some(err);
                break;
            }
        }
    }
    drop(sink);
    drop(source);
    let too_large = total > max_bytes;
    if too_large {
        let _ = gzip.kill();
    }
    let gzip_status = gzip.wait().map_err(failed)?;
    let tar_status = tar.wait().map_err(failed)?;
    if too_large {
        return Err(format!("package expands beyond {max_bytes} bytes"));
    }
    if let Some(err) = copy_err {
        return Err(failed(err));
    }
    if !gzip_status.success() || !tar_status.success() {
        return Err(format!(
            "'{}' is not a valid .tar.gz archive",
            archive.display()
        ));
    }
    Ok(())
}

/// Packages hold plain files only: a link could expose files outside them.
fn reject_special_files(directory: &Path, entries: &mut usize) -> Result<(), String> {
    let failed = |err: io::Error| format!("failed to inspect '{}': {err}", directory.display());
    for entry in fs::read_dir(directory).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let kind = entry.file_type().map_err(failed)?;
        *entries += 1;
        if *entries > MAX_PACKAGE_ENTRIES {
            return Err(format!(
                "package has more than {MAX_PACKAGE_ENTRIES} entries"
            ));
        }
        if kind.is_dir() {
            reject_special_files(&entry.path(), entries)?;
        } else if !kind.is_file() {
            return Err(format!(
                "package entry '{}' is not a regular file",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpack_rejects_links_and_oversized_archives() {
        let root = std::env::temp_dir().join(format!("vds4e-unpack-{}", std::process::id()));
        let source = root.join("source");
        fs::create_dir_all(&source).expect("create source");
        std::os::unix::fs::symlink("/etc/hostname", source.join("asset.png")).expect("link");
        fs::write(source.join("zeros"), vec![0_u8; 256 * 1024]).expect("write");
        let archive = root.join("package.tar.gz");
        let status = Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&source)
            .arg(".")
            .status()
            .expect("tar");
        assert!(status.success());

        let error = unpack_device_package(&archive, &root.join("linked")).unwrap_err();
        assert!(error.contains("not a regular file"), "{error}");

        let bounded = root.join("bounded");
        fs::create_dir_all(&bounded).expect("create output");
        let error = extract_bounded(&archive, &bounded, 64 * 1024).unwrap_err();
        assert!(error.contains("expands beyond"), "{error}");
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn packs_and_unpacks_an_example_package() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("apps")
            .parent()
            .expect("root")
            .to_path_buf();
        let src_package = repo_root.join("device-models/examples/generic-i2c-register");
        let temp_dir = std::env::temp_dir().join(format!("vds4e-pack-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).expect("temp dir creation");

        let archive = temp_dir.join("test-sensor.tar.gz");
        let packed = pack_device_package(&src_package, Some(&archive))
            .expect("packing device package should succeed");
        assert!(packed.exists());

        let unpack_dest = temp_dir.join("unpacked-sensor");
        let unpacked = unpack_device_package(&packed, &unpack_dest)
            .expect("unpacking device package should succeed");
        assert!(unpacked.join("device-package.yaml").exists());

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
