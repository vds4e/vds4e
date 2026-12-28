# 0015: Distribute device packages as OCI artifacts

- Status: Accepted
- Date: 2026-12-28

## Context

Device packages can be copied or imported as files, but there is no way to
fetch a specific version by name. Operating a dedicated registry service is
not justified for the current number of packages.

## Decision

1. **Use an OCI registry.** A package is a reproducible `tar.gz` layer of the
   package directory, pushed and pulled by `vds-cli package`. GitHub Container
   Registry is the default host. Plain HTTP is used only for a registry written
   as a loopback address.

2. **A published version is immutable.** A push to a tag that already holds the
   same files does nothing; a tag holding other files is an error. Publishing
   can therefore be rerun.

3. **Packages stay untrusted input.** Archives have a bounded download and
   unpacked size, and links and special files are rejected. A pulled package
   passes the same manifest validation as a local one, and the server also
   checks that it has the ID and version the catalog lists.

4. **Credentials stay with their registry.** A token found in the environment
   is sent to `ghcr.io` only (and to the GitHub API for `package list`). Any
   other registry needs an explicit token. Tokens are never passed as process
   arguments, and are not forwarded to a different upload host.

5. **The server installs catalog entries only.** The control API accepts
   exactly the image references in its built-in catalog, so a web page or
   script cannot make it fetch an arbitrary image. The CLI can pull any image.

6. **The server's templates follow the device store.** Configured packages and
   installed ones are both device templates, with the configured one winning on
   equal IDs. A broken store entry is listed with its error and hides nothing
   else. A package cannot be uninstalled while a device created from it exists.

7. **Uninstall touches installed packages only.** The ID must be a plain
   directory name inside the device store.

8. **User files in the store are never replaced.** Started from a source
   checkout, VDS4E copies a configured repository example into the store and
   marks the copy with a digest of what it wrote. It writes that store slot only
   when the slot is free or still holds an unchanged marked copy. A package that
   was imported, pulled, installed by hand, or edited after copying is left
   alone, and the server loads the configured example directory instead.

9. **Installation is all or nothing.** The store receives a package by renaming
   a complete staged copy; `package pull` and `package install` require an
   absent or empty target directory.

## Alternatives

- **A Git repository as the index and the storage.** Rejected as the storage:
  versions become tags or directories, and every client needs Git.
- **A custom HTTP registry.** Rejected: hosting, accounts and integrity checks
  would have to be built and operated.

## Consequences

- Versioned installation works with an existing public service and no VDS4E
  account.
- Packages are not signed. Content is verified against the digest in the
  manifest, which does not prove who published it.
- The catalog is compiled into the server, so listing a new package needs a
  release. A test keeps the catalog equal to the bundled packages.
- Any change to a published package needs a new version.
- A store copy that VDS4E no longer manages keeps its version until the user
  uninstalls it, even when the repository example moves on.
- The release workflow publishes the packages after the Debian release.
- Known gaps: `package install` writes into a project directory and its
  configuration, while the server installs into the device store; scenarios of
  installed but unconfigured packages are not loaded; runtime devices do not
  survive a restart.

## Migration impact

Additive for configurations and local packages. Store copies written by earlier
versions carry no digest; an edit is then recognised by file times. `package
pull` and `package install` no longer write into a non-empty directory. The
feature stays experimental until packages are published.
