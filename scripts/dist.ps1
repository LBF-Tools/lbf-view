# SPDX-License-Identifier: MIT
# Builds and packages a portable zip: <exe>-<version>-<arch>.zip
#   ./scripts/dist.ps1 [-Target x86_64-pc-windows-msvc] [-Version 0.1.0] [-Out dist] [-Symbols symbols]
# The work is done by the shared script in lbf-sdk, checked out next to this repo.
$ErrorActionPreference = "Stop"
$shared = Join-Path $PSScriptRoot "../../lbf-sdk/scripts/dist.ps1"
if (-not (Test-Path $shared)) { throw "check out LBF-Tools/lbf-sdk next to this repo first" }
& $shared -Root (Split-Path -Parent $PSScriptRoot) @args
