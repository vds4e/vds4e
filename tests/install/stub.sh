#!/usr/bin/env bash
set -Eeuo pipefail

tool=${0##*/}
printf '%s' "$tool" >> "$FIXTURE_LOG"
printf ' %s' "$@" >> "$FIXTURE_LOG"
printf '\n' >> "$FIXTURE_LOG"

assert_no_stdin() {
    local line
    if IFS= read -r line; then
        printf 'Unexpected script input in %s: %s\n' "$tool" "$line" >> "$FIXTURE_LOG"
        exit 97
    fi
}

case $tool in
    curl)
        assert_no_stdin
        [[ $1 == --disable ]] || exit 98
        output='' proto='' proto_redir='' tls=0 fail=0 max_size='' retry='' timeout=''
        while (( $# )); do
            case $1 in
                --output) output=$2; shift ;;
                --proto) proto=$2; shift ;;
                --proto-redir) proto_redir=$2; shift ;;
                --tlsv1.2) tls=1 ;;
                --fail) fail=1 ;;
                --max-filesize) max_size=$2; shift ;;
                --retry) retry=$2; shift ;;
                --max-time) timeout=$2; shift ;;
                --) shift; break ;;
            esac
            shift
        done
        [[ $proto == '=https' && $proto_redir == '=https' && $tls == 1 && $fail == 1 &&
            $max_size =~ ^[1-9][0-9]+$ && $retry == 2 && $timeout =~ ^[1-9][0-9]+$ ]]
        url=$1
        releases=https://github.com/vds4e/vds4e/releases
        http=${FIXTURE_HTTP:-200}
        if [[ $url == "$releases/latest" ]]; then
            if [[ $http == 200 ]]; then
                url=${FIXTURE_LATEST_URL:-$releases/tag/v0.1.2}
                printf 'release HTML\n' > "$output"
            fi
        elif [[ $url =~ ^$releases/download/v([0-9.]+)/(vds4e_[0-9.]+_amd64\.deb(\.sha256)?)$ ]]; then
            if [[ $http == 200 ]]; then
                asset=${BASH_REMATCH[2]}
                if [[ -f $FIXTURE_ASSETS/$asset ]]; then
                    cp -- "$FIXTURE_ASSETS/$asset" "$output"
                else
                    http=404
                fi
            fi
        else
            exit 98
        fi
        printf '%s\n%s' "$http" "$url"
        [[ $http == 200 ]] || exit 22
        ;;
    sudo)
        assert_no_stdin
        [[ $1 == --non-interactive ]] && shift
        [[ $1 == DEBIAN_FRONTEND=noninteractive && $2 == apt-get ]]
        exec env "$@"
        ;;
    apt-get)
        assert_no_stdin
        if [[ ${FIXTURE_TERM:-0} == 1 ]]; then
            kill -TERM "$PPID"
            exit 1
        fi
        if [[ $1 == --simulate ]]; then
            if [[ ${FIXTURE_NEEDS_UPDATE:-0} == 1 && ! -e $FIXTURE_LOG.updated ]]; then
                printf 'The following packages have unmet dependencies:\n' >&2
                exit 100
            fi
            if [[ ${FIXTURE_BAD_PLAN:-0} == 1 ]]; then
                printf 'E: APT is configured incorrectly.\n' >&2
                exit 100
            fi
        elif [[ $1 == update ]]; then
            [[ ${DEBIAN_FRONTEND:-} == noninteractive ]]
            touch "$FIXTURE_LOG.updated"
        else
            [[ ${DEBIAN_FRONTEND:-} == noninteractive && $1 == -y ]]
            deb=${!#}
            [[ $(stat -c %a -- "$deb") == 644 && $(stat -c %a -- "${deb%/*}") == 711 ]]
            exit "${FIXTURE_APT_FAIL:-0}"
        fi
        ;;
    dpkg-query)
        assert_no_stdin
        if [[ -n ${FIXTURE_INSTALLED:-} ]]; then
            printf '%s\t%s\n' "${FIXTURE_STATUS:-installed}" "$FIXTURE_INSTALLED"
        else
            exit 1
        fi
        ;;
    dpkg)
        assert_no_stdin
        if [[ $1 == --print-architecture ]]; then
            printf '%s\n' "${FIXTURE_DPKG_ARCH:-amd64}"
        else
            [[ $1 == --compare-versions ]]
            exec /usr/bin/dpkg "$@"
        fi
        ;;
    uname)
        assert_no_stdin
        case $1 in
            -m) printf '%s\n' "${FIXTURE_MACHINE:-x86_64}" ;;
            -s) printf 'Linux\n' ;;
            *) exit 98 ;;
        esac
        ;;
    mktemp)
        assert_no_stdin
        dir=$(/usr/bin/mktemp "$@")
        printf '%s\n' "$dir" >> "$FIXTURE_LOG.dirs"
        printf '%s\n' "$dir"
        ;;
    systemctl)
        assert_no_stdin
        [[ $* == 'is-active --quiet vds4e.service' ]]
        [[ ${FIXTURE_ACTIVE:-0} == 1 ]]
        ;;
    vds4e)
        assert_no_stdin
        [[ $* == --check-config && ${VDS4E_CONFIG:-} == /etc/vds4e/vds-server.yaml ]]
        exit "${FIXTURE_CONFIG_FAIL:-0}"
        ;;
    vds-cli)
        assert_no_stdin
        [[ $* == --help ]]
        if [[ ${FIXTURE_DOCTOR:-0} == 1 ]]; then
            printf 'USAGE:\n    vds-cli doctor [--json]\n'
        else
            printf 'USAGE:\n    vds-cli spi-transfer\n'
        fi
        ;;
    *) exit 98 ;;
esac
