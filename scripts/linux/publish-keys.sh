# Sourced by the workflows' publish steps: puts the signing key ($LINUX_GPG_PRIVATE_KEY) and the AUR key
# ($AUR_SSH_PRIVATE_KEY) where publish.sh reads them, in a folder that goes when the step ends.
keys=$(mktemp -d)
trap 'rm -rf "$keys"' EXIT
export GNUPGHOME="$keys/gnupg" AUR_SSH_KEY="$keys/aur"
mkdir -m 700 "$GNUPGHOME"
gpg --batch --quiet --import <<<"$LINUX_GPG_PRIVATE_KEY"
BAY_GPG_KEY=$(gpg --list-secret-keys --with-colons | awk -F: '$1 == "fpr" { print $10; exit }')
export BAY_GPG_KEY
(umask 077 && printf '%s\n' "$AUR_SSH_PRIVATE_KEY" >"$AUR_SSH_KEY")
