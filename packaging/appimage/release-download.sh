release_download() {
    repo=$1 tag=$2 asset=$3 destination=$4
    case $tag in *[!v0-9.]*|'') return 1;; esac
    printf '%s\n' "$tag" | grep -Eq '^v[0-9]{1,9}\.[0-9]{1,9}\.[0-9]{1,9}$' || return 1
    case $asset in
        "MustelaVPN-$tag-x86_64.AppImage"|"MustelaService-$tag-x86_64.tar.gz") ;;
        *) return 1;;
    esac
    url=https://github.com/$repo/releases/download/$tag/$asset
    http_get() {
        curl --disable --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
            --connect-timeout 10 --max-time 180 --max-filesize "$3" --output "$2" "$1"
    }
    http_get "$url.sha256" "$destination.sha256" 1024 || return 1
    digest=$(awk -v image="$asset" 'NR==1 && NF==2 && $2==image && length($1)==64 && $1 ~ /^[0-9a-f]+$/ {print $1}' "$destination.sha256")
    [ -n "$digest" ] || return 1
    http_get "$url" "$destination" 150000000 || return 1
    printf '%s  %s\n' "$digest" "$destination" | sha256sum -c -
}
