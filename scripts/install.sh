#!/usr/bin/env bash
# Parse the complete group before executing anything, including when piped to Bash.
# The closing brace is the final byte so every shorter prefix is incomplete.
{
set -Eeuo pipefail

usage() {
    cat <<'HELP'
Usage: install.sh [--version VERSION] [--yes] [--dry-run] [--verbose] [--no-color]

Install the latest stable VDS4E Debian package on a supported amd64 system.

  --version VERSION  Install a specific release (1.2.3 or v1.2.3).
  --yes              Skip confirmation. Without a terminal, sudo must work
                     noninteractively if elevation is needed.
  --dry-run          Verify the package and show the APT commands without elevation.
  --verbose          Show download, APT simulation and command details.
  --no-color         Disable color (also disabled by NO_COLOR or non-TTY output).
  --help             Show this help.

Exit codes
   0  Success (including an already installed version or a completed dry run)
   1  Unexpected local failure
   2  Invalid arguments
   3  Missing prerequisite
   4  Unsupported operating system or architecture
   5  Release lookup or download failed
   6  Checksum or package metadata verification failed
   7  Confirmation declined or unavailable
   8  Downgrade refused
   9  Package status or APT operation failed
  10  Package installed, but configuration validation failed
 130  Interrupted (SIGINT)
 143  Terminated (SIGTERM)
HELP
}

warn() {
    printf '%sWarning:%s %s\n' "$yellow" "$reset" "$*" >&2
}

die() {
    local status=$1
    shift
    printf '%sError:%s %s\n' "$red" "$reset" "$*" >&2
    exit "$status"
}

valid_version() {
    local LC_ALL=C
    [[ ${#1} -le 64 && $1 =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]
}

parse_args() {
    while (( $# )); do
        case $1 in
            --version)
                (( $# >= 2 )) || die 2 '--version needs a value such as 1.2.3.'
                version=${2#v}
                valid_version "$version" || die 2 'Invalid version. Use 1.2.3 or v1.2.3.'
                shift
                ;;
            --yes) yes=1 ;;
            --dry-run) dry_run=1 ;;
            --verbose) verbose=1 ;;
            --no-color) ;;
            --help) help=1 ;;
            *) die 2 'Unknown option. Run with --help for usage.' ;;
        esac
        shift
    done
}

require_commands() {
    local tool
    for tool in "$@"; do
        command -v "$tool" >/dev/null ||
            die 3 "Required command '$tool' is missing. Install it and rerun the installer."
    done
}

supported_os() {
    local os_release=$1 key value id='' version_id='' id_like='' ubuntu='' debian=''
    local -a families
    [[ -r $os_release ]] || return 1

    # Read only the fields we recognize. Never execute os-release as shell code.
    while IFS='=' read -r key value || [[ -n $key ]]; do
        case $value in
            \"*\") value=${value:1:-1} ;;
            \'*\') value=${value:1:-1} ;;
        esac
        case $key in
            ID) id=$value ;;
            VERSION_ID) version_id=$value ;;
            ID_LIKE) id_like=$value ;;
            UBUNTU_CODENAME) ubuntu=$value ;;
            DEBIAN_CODENAME) debian=$value ;;
        esac
    done < "$os_release"

    case $id in
        ubuntu) [[ $version_id == 22.04 || $version_id == 24.04 ]]; return ;;
        debian) [[ $version_id == 12 ]]; return ;;
        '') return 1 ;;
    esac

    read -r -a families <<< "$id_like"
    local family ubuntu_like=0 debian_like=0
    for family in "${families[@]}"; do
        case $family in
            ubuntu) ubuntu_like=1 ;;
            debian) debian_like=1 ;;
        esac
    done
    if (( ubuntu_like )) && [[ -n $ubuntu ]]; then
        [[ $ubuntu == jammy || $ubuntu == noble ]]
    else
        (( debian_like )) && [[ $debian == bookworm ]]
    fi
}

check_platform() {
    # The offline suite substitutes an os-release fixture only.
    local os_release=${VDS4E_INSTALL_TEST_OS_RELEASE:-/etc/os-release}
    if [[ $(uname -s) != Linux || $(uname -m) != x86_64 || $(dpkg --print-architecture) != amd64 ]]; then
        die 4 "The release package requires amd64 Linux. Build from source: $source_build"
    fi
    supported_os "$os_release" ||
        die 4 "Supported bases are Ubuntu 22.04/24.04 and Debian 12 (libfuse3-3). Build from source: $source_build"
}

cleanup() {
    if [[ -n $workdir ]]; then
        rm -rf -- "$workdir"
    fi
}

fetch() {
    local url=$1 destination=$2 max_bytes=$3 resource=$4 response status
    if (( verbose )); then
        printf 'Downloading %s\n' "$url" >&2
    fi

    # Older curl versions only enforce --max-filesize when the server supplies
    # a size. Limit file writes as well, including chunked responses.
    if response=$(
        unset POSIXLY_CORRECT
        set +o posix
        ulimit -f "$((max_bytes / 1024))" || exit 1
        curl --disable --proto '=https' --proto-redir '=https' --tlsv1.2 \
            --fail --silent --show-error --location --max-redirs 5 \
            --connect-timeout 10 --max-time 120 --retry 2 --retry-max-time 150 \
            --max-filesize "$max_bytes" --output "$destination" \
            --write-out '%{http_code}\n%{url_effective}' -- "$url"
    ); then
        effective_url=${response#*$'\n'}
        return
    fi
    status=${response%%$'\n'*}
    case $status in
        403|429)
            die 5 "GitHub denied access to $resource (HTTP $status), possibly due to rate limiting. Retry later. If release lookup failed, try --version with a published tag."
            ;;
        404)
            die 5 "GitHub could not find $resource (HTTP 404). Check the published release and its assets at $releases."
            ;;
        *)
            die 5 "Could not download $resource (HTTP ${status:-unavailable}). Check network access to GitHub and retry."
            ;;
    esac
}

resolve_version() {
    if [[ -z $version ]]; then
        # GitHub's latest release redirect excludes drafts and prereleases.
        fetch "$releases/latest" "$workdir/latest.html" 4194304 'the latest stable release'
        [[ $effective_url == "$releases/tag/v"* ]] ||
            die 5 'GitHub did not redirect to a release tag. Check GitHub Releases and use --version.'
        version=${effective_url#"$releases/tag/v"}
        valid_version "$version" ||
            die 5 'GitHub returned an unsupported release tag. Check GitHub Releases and use --version.'
    fi
    asset="vds4e_${version}_amd64.deb"
    deb="$workdir/$asset"
}

check_installed() {
    local record status installed
    # The format string is expanded by dpkg-query.
    # shellcheck disable=SC2016
    if record=$(dpkg-query -W -f='${db:Status-Status}\t${Version}\n' vds4e 2>"$workdir/dpkg-query.err"); then
        IFS=$'\t' read -r status installed <<< "$record"
    else
        if [[ $? == 1 && -z $record ]]; then
            return
        fi
        cat "$workdir/dpkg-query.err" >&2
        die 9 'Could not read VDS4E package status. Check the dpkg database and retry.'
    fi
    case $status in
        not-installed|config-files) return ;;
        installed|unpacked|half-installed|half-configured|triggers-awaited|triggers-pending) ;;
        *) die 9 'Unexpected VDS4E package status. Check the dpkg database and retry.' ;;
    esac
    [[ -n $installed ]] || die 9 'The dpkg database did not report a VDS4E version.'
    if dpkg --compare-versions "$installed" gt "$version"; then
        die 8 "VDS4E $installed is newer than $version. Select the installed version or a newer release."
    fi
    if dpkg --compare-versions "$installed" eq "$version" && [[ $status == installed ]]; then
        printf 'VDS4E %s is already installed.\n' "$installed"
        next_steps
        exit 0
    fi
    upgrading=1
}

verify_package() {
    local checksum_line digest actual metadata
    local LC_ALL=C
    local checksum_pattern='^([0-9A-Fa-f]{64})[[:blank:]]+(\*)?([^[:blank:][:cntrl:]][^[:cntrl:]]*)$'
    # read succeeds with this delimiter only if there is a NUL byte.
    if IFS= read -r -d '' checksum_line < "$deb.sha256"; then
        die 6 "Invalid checksum file for $asset (NUL byte). Download both release assets again."
    fi
    checksum_line=${checksum_line%$'\n'}
    if [[ ! $checksum_line =~ $checksum_pattern ]]; then
        die 6 "Invalid checksum file for $asset. Expected exactly one SHA-256 entry."
    fi
    digest=${BASH_REMATCH[1],,}
    if [[ ${BASH_REMATCH[3]##*/} != "$asset" ]]; then
        die 6 "Checksum file names a different asset. Download the checksum for $asset."
    fi
    actual=$(sha256sum < "$deb") || die 6 "Could not hash $asset. Download the package again."
    [[ ${actual%% *} == "$digest" ]] ||
        die 6 "SHA-256 mismatch for $asset. Download both files again. Do not install this copy."

    # The format string is expanded by dpkg-deb.
    # shellcheck disable=SC2016
    metadata=$(dpkg-deb --show --showformat='${Package}\t${Version}\t${Architecture}\n' "$deb") ||
        die 6 "Could not read control fields from $asset. Download the release package again."
    [[ $metadata == "vds4e"$'\t'"$version"$'\tamd64' ]] ||
        die 6 "Unexpected metadata in $asset. Expected Package=vds4e, Version=$version, Architecture=amd64."
    printf 'Verified %s (SHA-256 and package metadata).\n' "$asset"
}

confirm() {
    local answer
    if (( yes || dry_run )); then
        return
    fi
    # Open the controlling terminal inside the group so a failed open is quiet.
    if ! { exec 3<>/dev/tty; } 2>/dev/null; then
        die 7 'No controlling terminal for confirmation. Use --yes for unattended installation or --dry-run to review.'
    fi
    printf 'Install VDS4E %s with APT? [y/N] ' "$version" >&3
    IFS= read -r -u 3 answer || answer=
    exec 3>&-
    case $answer in
        [yY]|[yY][eE][sS]) ;;
        *) die 7 'Installation declined. Rerun when ready to install.' ;;
    esac
}

print_command() {
    printf '  '
    printf '%q ' "$@"
    printf '\n'
}

simulate_install() {
    local status
    if LC_ALL=C apt-get --simulate "${apt_install[@]}" >"$workdir/apt-plan" 2>&1; then
        status=0
    else
        status=$?
    fi
    if (( verbose )); then
        cat "$workdir/apt-plan"
    fi
    return "$status"
}

run_apt() {
    if (( verbose )); then
        print_command "${elevate[@]}" "${apt_env[@]}" apt-get "$@"
    fi
    "${elevate[@]}" "${apt_env[@]}" apt-get "$@" </dev/null
}

install_package() {
    local refresh=0 active=0
    local -a elevate=() apt_env=(env DEBIAN_FRONTEND=noninteractive)
    if (( EUID != 0 )); then
        elevate=(sudo)
        if ! (: </dev/tty) 2>/dev/null; then
            elevate+=(--non-interactive)
        fi
        # sudo accepts a command-scoped environment assignment before apt-get.
        apt_env=(DEBIAN_FRONTEND=noninteractive)
    fi
    local -a apt_install=(-y --no-remove -o APT::Get::allow-Downgrades=false
        -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold install "$deb")

    if ! simulate_install; then
        local plan
        plan=$(<"$workdir/apt-plan")
        case $plan in
            *'unmet dependencies'*|*'Unable to locate package'*|*'has no installation candidate'*) refresh=1 ;;
            *)
                cat "$workdir/apt-plan" >&2
                die 9 'APT could not plan the installation. Resolve the APT error and retry.'
                ;;
        esac
    fi
    if (( dry_run )); then
        printf 'Dry run. APT commands that would run\n'
        if (( refresh )); then
            print_command "${elevate[@]}" "${apt_env[@]}" apt-get update
        fi
        print_command "${elevate[@]}" "${apt_env[@]}" apt-get "${apt_install[@]}"
        return
    fi
    if (( EUID != 0 )); then
        require_commands sudo
    fi
    confirm

    # The directory stays owner-writable only. _apt can traverse it and read
    # the verified .deb, while the checksum and other files remain private.
    chmod 0644 -- "$deb"
    chmod 0711 -- "$workdir"
    if (( upgrading )) && command -v systemctl >/dev/null &&
        systemctl is-active --quiet vds4e.service; then
        active=1
    fi
    if (( refresh )); then
        printf 'Refreshing APT indexes to resolve package dependencies.\n'
        run_apt update || die 9 'APT update failed. Check configured repositories and retry.'
        if ! simulate_install; then
            cat "$workdir/apt-plan" >&2
            die 9 'APT still cannot plan the installation. Check repositories and dependency availability.'
        fi
    fi
    run_apt "${apt_install[@]}" ||
        die 9 'APT install failed. Check the APT output, sudo access and package repositories, then retry.'
    printf 'APT installed VDS4E %s. Modified configuration is kept. If dpkg saved a replacement, review %s.dpkg-dist.\n' \
        "$version" "$config"
    if (( active )); then
        printf 'After the configuration validates, restart the running service with sudo systemctl restart vds4e.\n'
    fi
    if ! VDS4E_CONFIG="$config" PATH="/usr/bin:$PATH" vds4e --check-config; then
        die 10 "The package is installed, but $config failed validation. Review the output and rerun vds4e --check-config after correcting the configuration."
    fi
    # Launch in the invoking user's desktop session after installation.
    if (( EUID != 0 )) && [[ -n ${DISPLAY:-}${WAYLAND_DISPLAY:-} &&
        -n ${DBUS_SESSION_BUS_ADDRESS:-} && -x /usr/bin/vds4e-tray ]] &&
        command -v gio >/dev/null; then
        gio launch /usr/share/applications/vds4e-tray.desktop >/dev/null 2>&1 || true
    fi
    next_steps
}

next_steps() {
    local cli_help
    printf 'Run vds4e and open http://127.0.0.1:8080/.\n'
    if cli_help=$(PATH="/usr/bin:$PATH" vds-cli --help 2>/dev/null) &&
        [[ $cli_help =~ (^|[[:space:]])vds-cli[[:blank:]]+doctor([[:space:]]|$) ]]; then
        printf 'Run vds-cli doctor to check host readiness.\n'
    fi
    printf 'Optional system service: sudo systemctl enable --now vds4e\n'
}

main() {
    local version='' asset='' deb='' effective_url=''
    workdir=''
    local yes=0 dry_run=0 verbose=0 no_color=0 help=0 upgrading=0
    local yellow='' red='' reset=''
    local releases='https://github.com/vds4e/vds4e/releases'
    local source_build='https://github.com/vds4e/vds4e#from-source'
    local config='/etc/vds4e/vds-server.yaml'

    # Color setup precedes parsing so argument errors are also color-free when requested.
    local arg
    for arg in "$@"; do
        if [[ $arg == --no-color ]]; then
            no_color=1
        fi
    done
    if [[ -t 2 && ! -v NO_COLOR ]] && (( ! no_color )); then
        yellow=$'\033[33m'
        red=$'\033[31m'
        reset=$'\033[0m'
    fi
    parse_args "$@"
    if (( help )); then
        usage
        return
    fi
    require_commands uname dpkg
    check_platform
    require_commands curl dpkg-query dpkg-deb apt-get sha256sum mktemp chmod rm cat env

    if [[ -e /usr/local/bin/vds-server || -L /usr/local/bin/vds-server ]]; then
        warn '/usr/local/bin/vds-server from a source installation can shadow /usr/bin/vds-server. Use /usr/bin/vds4e to launch the packaged server.'
    fi
    umask 077
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    workdir=$(mktemp -d /tmp/vds4e-install.XXXXXXXX) ||
        die 1 'Could not create a temporary directory under /tmp. Check free space and permissions.'
    resolve_version
    check_installed
    fetch "$releases/download/v$version/$asset.sha256" "$deb.sha256" 16384 'the release checksum'
    fetch "$releases/download/v$version/$asset" "$deb" 268435456 'the release package'
    verify_package
    install_package
} </dev/null

main "$@"
}