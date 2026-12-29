#!/bin/bash
# BayEngine builds Chromium's native framework directly on Apple silicon.
set -euo pipefail
source "$(dirname "$0")/gn_defines.sh"
# Keep the public CDM identifier used by prior Bay releases for persistent DRM sessions.
printf '%s\n' "${_gn_args[@]}" \
  'target_cpu="arm64"' is_component_build=false clang_use_chrome_plugins=false \
  enable_cdm_host_verification=true enable_cdm_storage_id=true enable_rlz=false \
  'alternate_cdm_storage_id_key="968b476909da4373b08903c28e859454"' \
  enable_downgrade_processing=false enable_resource_allowlist_generation=false \
  optimize_webui=true enable_dsyms=false enable_stripping=false
