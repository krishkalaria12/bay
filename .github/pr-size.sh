#!/bin/bash
# Labels pull requests by how many lines there are to read: bash .github/pr-size.sh <number>...
# Lock files, vendored code, fixtures and generated files don't count.
set -euo pipefail
: "${GITHUB_REPOSITORY:?}"
labels="size/XS size/S size/M size/L size/XL"

size_of() {
  if (($1 < 50)); then echo size/XS
  elif (($1 < 250)); then echo size/S
  elif (($1 < 1000)); then echo size/M
  elif (($1 < 3000)); then echo size/L
  else echo size/XL; fi
}

make_labels() {
  gh label create size/XS --color 2da44e --description "Under 50 changed lines" --force
  gh label create size/S --color 7bc96f --description "50 to 249 changed lines" --force
  gh label create size/M --color dbab09 --description "250 to 999 changed lines" --force
  gh label create size/L --color e36209 --description "1,000 to 2,999 changed lines" --force
  gh label create size/XL --color cf222e --description "3,000 changed lines or more" --force
}

export GH_REPO="$GITHUB_REPOSITORY"
known=$(gh label list --search size/ --limit 100 --json name --jq '.[].name')
for label in $labels; do
  grep -qx "$label" <<<"$known" || { make_labels; break; }
done

for number in "$@"; do
  [[ $number =~ ^[0-9]+$ ]] || { echo "Not a pull request number: $number" >&2; exit 1; }
  lines=$(gh api --paginate "repos/$GITHUB_REPOSITORY/pulls/$number/files?per_page=100" --jq '
    .[] | select(.filename | test(
      "(^|/)(Cargo\\.lock|pnpm-lock\\.yaml|package-lock\\.json|Package\\.resolved)$|^third_party/|(^|/)fixtures/|(^|/)BayTokens\\.(swift|kt)$"
    ) | not) | .changes' | awk '{ total += $1 } END { print total + 0 }')
  size=$(size_of "$lines")
  current=$(gh api "repos/$GITHUB_REPOSITORY/issues/$number/labels?per_page=100" --jq '.[].name')
  if ! grep -qx "$size" <<<"$current"; then
    gh api "repos/$GITHUB_REPOSITORY/issues/$number/labels" -f "labels[]=$size" --silent
  fi
  for label in $labels; do
    if [[ $label != "$size" ]] && grep -qx "$label" <<<"$current"; then
      gh api -X DELETE "repos/$GITHUB_REPOSITORY/issues/$number/labels/${label/\//%2F}" --silent
    fi
  done
  echo "#$number: $lines lines, $size"
done
