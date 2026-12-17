# Sourced by the Ubuntu 24.04 CI steps for distribution packages only.
# Exclude unrelated package feeds for this update and its matching install.
# No source file, trust setting or later step on the runner is changed.
ubuntu_archive="/etc/apt/sources.list.d/ubuntu.sources"
if [[ ! -s "$ubuntu_archive" ]]; then
  echo "Ubuntu archive sources not found" >&2
  return 1
fi
ubuntu_parts=$(mktemp -d "${RUNNER_TEMP:?}/ubuntu-parts.XXXXXXXX")
ubuntu_apt=(
  -o "Dir::Etc::SourceList=$ubuntu_archive"
  -o "Dir::Etc::SourceParts=$ubuntu_parts"
)
