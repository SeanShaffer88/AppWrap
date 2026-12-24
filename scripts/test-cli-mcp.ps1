param(
    [Parameter(Mandatory = $true)]
    [string]$Executable,
    [string]$RuntimeTemplate
)

$ErrorActionPreference = 'Stop'
$resolved = (Resolve-Path $Executable).Path
if ([string]::IsNullOrWhiteSpace($RuntimeTemplate)) { $RuntimeTemplate = $resolved }
$runtimeTemplatePath = (Resolve-Path $RuntimeTemplate).Path
$temporary = Join-Path ([System.IO.Path]::GetTempPath()) ("appwrap-mcp-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $temporary | Out-Null
$source = Join-Path $temporary 'source'
New-Item -ItemType Directory -Path $source | Out-Null
Set-Content -LiteralPath (Join-Path $source 'App.exe') -Value 'hello world!' -NoNewline
Set-Content -LiteralPath (Join-Path $source 'extras.txt') -Value '1234567890' -NoNewline
$repository = Split-Path $PSScriptRoot -Parent
$manifest = (Resolve-Path (Join-Path $repository 'ui/examples/minimal.toml')).Path
$signingKey = Join-Path $temporary 'release.key'
$installer = Join-Path $temporary 'Sample-Setup.exe'

function Start-AppWrapMcp {
    $info = [System.Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $resolved
    $info.Arguments = '--mcp'
    $info.UseShellExecute = $false
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    $info.Environment['APPWRAP_HEADLESS'] = '1'
    return [System.Diagnostics.Process]::Start($info)
}

function Read-Response($process, $id) {
    while ($null -ne ($line = $process.StandardOutput.ReadLine())) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $response = $line | ConvertFrom-Json
        if ($null -ne $response.id -and "$($response.id)" -eq "$id") { return $response }
    }
    throw "MCP exited before responding to request $id. $($process.StandardError.ReadToEnd())"
}

try {
    $process = Start-AppWrapMcp
    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 1; method = 'initialize'; params = @{ protocolVersion = '2025-11-25'; capabilities = @{}; clientInfo = @{ name = 'appwrap-ci'; version = '1' } } } | ConvertTo-Json -Depth 8 -Compress))
    $initialize = Read-Response $process 1
    if ($initialize.result.serverInfo.name -ne 'appwrap') { throw 'MCP initialization did not identify AppWrap.' }
    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; method = 'notifications/initialized' } | ConvertTo-Json -Compress))

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 2; method = 'tools/list' } | ConvertTo-Json -Compress))
    $tools = Read-Response $process 2
    $names = @($tools.result.tools | ForEach-Object { $_.name })
    foreach ($required in @('appwrap_command', 'appwrap_help', 'validate_package', 'analyze_package', 'scan_source_folder', 'compile_package', 'preview_install', 'verify_installer', 'verify_receipt', 'read_run_log', 'check_environment', 'inspect_installer', 'check_update', 'list_plugins', 'rollback_list', 'rollback_to', 'recommend_package', 'template_list', 'template_export', 'template_import', 'telemetry_status', 'telemetry_set', 'install_app', 'uninstall_app', 'apply_update', 'self_update', 'keygen', 'sign_authenticode', 'create_delta', 'apply_delta', 'save_receipt', 'finish_action')) {
        if ($names -notcontains $required) { throw "MCP tool list is missing $required." }
    }

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 3; method = 'tools/call'; params = @{ name = 'appwrap_command'; arguments = @{ command = 'scan'; arguments = @($source); timeout_seconds = 60 } } } | ConvertTo-Json -Depth 8 -Compress))
    $scan = Read-Response $process 3
    if ($scan.result.isError) { throw "MCP scan failed: $($scan.result.content[0].text)" }
    $scanData = $scan.result.structuredContent
    $scanSources = @($scanData.files | ForEach-Object { $_.source } | Sort-Object)
    if ($scanSources.Count -ne 2 -or $scanSources[0] -ne 'App.exe' -or $scanSources[1] -ne 'extras.txt') {
        throw "MCP scan returned the wrong local payload: $($scanData | ConvertTo-Json -Depth 8 -Compress)"
    }

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 4; method = 'tools/call'; params = @{ name = 'appwrap_command'; arguments = @{ command = 'validate'; arguments = @((Join-Path $temporary 'missing.toml')) } } } | ConvertTo-Json -Depth 8 -Compress))
    $failure = Read-Response $process 4
    if (-not $failure.result.isError -or $failure.result.structuredContent.error.code -ne 'io') { throw 'MCP did not return a structured local failure.' }

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 5; method = 'tools/call'; params = @{ name = 'appwrap_command'; arguments = @{ command = 'keygen'; arguments = @($signingKey) } } } | ConvertTo-Json -Depth 8 -Compress))
    $keygen = Read-Response $process 5
    if ($keygen.result.isError) { throw "MCP keygen failed: $($keygen.result.content[0].text)" }
    $trustedKey = $keygen.result.structuredContent.public_key

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 6; method = 'tools/call'; params = @{ name = 'compile_package'; arguments = @{ manifest = $manifest; source_root = $source; output = $installer; runtime_template = $runtimeTemplatePath; signing_key = $signingKey; key_id = 'release' } } } | ConvertTo-Json -Depth 8 -Compress))
    $build = Read-Response $process 6
    if ($build.result.isError) { throw "MCP compile failed: $($build.result.content[0].text)" }
    if (-not (Test-Path $installer)) { throw 'MCP compile did not produce an installer.' }

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 7; method = 'tools/call'; params = @{ name = 'verify_installer'; arguments = @{ installer = $installer; trusted_key = $trustedKey } } } | ConvertTo-Json -Depth 8 -Compress))
    $verify = Read-Response $process 7
    if ($verify.result.isError -or -not $verify.result.structuredContent.trusted) { throw 'MCP could not verify the compiled installer signer.' }

    $receipt = [System.IO.Path]::ChangeExtension($installer, 'build.json')
    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 8; method = 'tools/call'; params = @{ name = 'verify_receipt'; arguments = @{ receipt = $receipt } } } | ConvertTo-Json -Depth 8 -Compress))
    $receiptCheck = Read-Response $process 8
    if ($receiptCheck.result.isError -or -not $receiptCheck.result.structuredContent.valid) { throw 'MCP could not verify the build receipt output hash.' }

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 9; method = 'tools/call'; params = @{ name = 'check_environment'; arguments = @{} } } | ConvertTo-Json -Depth 8 -Compress))
    $environment = Read-Response $process 9
    if ($environment.result.isError) { throw "MCP check_environment failed: $($environment.result.content[0].text)" }

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 10; method = 'tools/call'; params = @{ name = 'inspect_installer'; arguments = @{ installer = $installer } } } | ConvertTo-Json -Depth 8 -Compress))
    $inspect = Read-Response $process 10
    if ($inspect.result.isError) { throw "MCP inspect_installer failed: $($inspect.result.content[0].text)" }

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 11; method = 'tools/call'; params = @{ name = 'telemetry_status'; arguments = @{} } } | ConvertTo-Json -Depth 8 -Compress))
    $telemetry = Read-Response $process 11
    if ($telemetry.result.isError) { throw "MCP telemetry_status failed: $($telemetry.result.content[0].text)" }

    $process.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = 12; method = 'tools/call'; params = @{ name = 'install_app'; arguments = @{ installer = $installer; dry_run = $true; no_launch = $true; trusted_key = $trustedKey } } } | ConvertTo-Json -Depth 8 -Compress))
    $dryRun = Read-Response $process 12
    if ($dryRun.result.isError) { throw "MCP install_app dry_run failed: $($dryRun.result.content[0].text)" }

    $reviewPath = Join-Path $temporary 'Migration Sample.nsi'
    $projectLines = @('Name "Local review"', 'Section', 'SetOutPath $INSTDIR', 'File "not-present.exe"', 'SectionEnd')
    Set-Content -LiteralPath $reviewPath -Value $projectLines -Encoding utf8
    $reviewHash = (Get-FileHash -LiteralPath $reviewPath).Hash
    $process.StandardInput.WriteLine((@{ jsonrpc='2.0'; id=13; method='tools/call'; params=@{ name='appwrap_command'; arguments=@{ command='import'; arguments=@($reviewPath, '--root', $temporary); timeout_seconds=30 } } } | ConvertTo-Json -Depth 8 -Compress))
    $review = Read-Response $process 13
    $reviewData = $review.result.structuredContent
    if ($review.result.isError -or $reviewData.outcome -ne 'manual_work' -or $reviewData.nsis_review.files.Count -ne 1 -or $null -ne $reviewData.manifest) {
        throw 'MCP did not return the NSIS manual-work report.'
    }
    if ((Get-FileHash -LiteralPath $reviewPath).Hash -ne $reviewHash) { throw 'MCP changed the source project.' }

    $blockedPath = Join-Path $temporary 'Blocked Migration Sample.nsi'
    Set-Content -LiteralPath $blockedPath -Value (@('!include "not-present.nsh"') + $projectLines) -Encoding utf8
    $process.StandardInput.WriteLine((@{ jsonrpc='2.0'; id=14; method='tools/call'; params=@{ name='appwrap_command'; arguments=@{ command='import'; arguments=@($blockedPath, '--from', 'nsis'); timeout_seconds=30 } } } | ConvertTo-Json -Depth 8 -Compress))
    $blocked = Read-Response $process 14
    if ($blocked.result.isError -or $blocked.result.structuredContent.outcome -ne 'blocked' -or $blocked.result.structuredContent.findings.code -notcontains 'nsis.preprocessor') {
        throw 'MCP did not preserve the blocked review and its findings.'
    }

    $unrequested = Join-Path $temporary 'must-not-write.json'
    $process.StandardInput.WriteLine((@{ jsonrpc='2.0'; id=15; method='tools/call'; params=@{ name='appwrap_command'; arguments=@{ command='import'; arguments=@($reviewPath, '--report', $unrequested); timeout_seconds=30 } } } | ConvertTo-Json -Depth 8 -Compress))
    $writeAttempt = Read-Response $process 15
    if (-not $writeAttempt.result.isError -or $writeAttempt.result.structuredContent.error.code -ne 'invalid_import_arguments' -or (Test-Path -LiteralPath $unrequested)) {
        throw 'MCP migration review did not reject report output.'
    }

    $aip = Join-Path $temporary 'Advanced Installer Review.aip'
    @(
        '<DOCUMENT Type="Advanced Installer" version="18.9.1" Modules="enterprise">'
        '<COMPONENT cid="caphyon.advinst.msicomp.MsiFilesComponent"><ROW File="proof.txt" SourcePath="not-present.txt"/></COMPONENT>'
        '<COMPONENT cid="caphyon.advinst.msicomp.MsiRemoveFileComponent"><ROW FileName="*.tmp"/></COMPONENT>'
        '</DOCUMENT>'
    ) | Set-Content -LiteralPath $aip -Encoding utf8
    $aipHash = (Get-FileHash -LiteralPath $aip).Hash
    $process.StandardInput.WriteLine((@{ jsonrpc='2.0'; id=16; method='tools/call'; params=@{ name='appwrap_command'; arguments=@{ command='import'; arguments=@($aip, '--from', 'advanced-installer'); timeout_seconds=30 } } } | ConvertTo-Json -Depth 8 -Compress))
    $aipReview = Read-Response $process 16
    $aipData = $aipReview.result.structuredContent
    if ($aipReview.result.isError -or $aipData.outcome -ne 'blocked' -or $aipData.advanced_installer_review.files.Count -ne 1 -or $aipData.findings.code -notcontains 'aip.removal' -or $null -ne $aipData.manifest) {
        throw 'MCP did not preserve the Advanced Installer review and removal blocker.'
    }
    if ((Get-FileHash -LiteralPath $aip).Hash -ne $aipHash) { throw 'MCP changed the Advanced Installer project.' }

    # Reuse the exact CI binary as an inert PE specimen: copy bytes only,
    # never invoke the specimen. Matching configuration is synthetic, not
    # AppWrap's actual runtime declaration.
    $hintFolder = Join-Path $temporary 'source hints'
    New-Item -ItemType Directory -Path $hintFolder | Out-Null
    $hintExe = Join-Path $hintFolder 'Candidate.exe'
    Copy-Item -LiteralPath $resolved -Destination $hintExe
    $hintConfig = Join-Path $hintFolder 'Candidate.runtimeconfig.json'
    '{"runtimeOptions":{"framework":{"name":"Microsoft.WindowsDesktop.App","version":"8.0.2"},"rollForward":"Disable"}}' | Set-Content -LiteralPath $hintConfig -Encoding utf8
    $hintExeHash = (Get-FileHash -LiteralPath $hintExe).Hash
    $hintConfigHash = (Get-FileHash -LiteralPath $hintConfig).Hash
    $process.StandardInput.WriteLine((@{ jsonrpc='2.0'; id=17; method='tools/call'; params=@{ name='appwrap_command'; arguments=@{ command='source-hints'; arguments=@($hintFolder); timeout_seconds=30 } } } | ConvertTo-Json -Depth 8 -Compress))
    $hintReply = Read-Response $process 17
    $hintCandidate = @($hintReply.result.structuredContent.candidates)
    if ($hintReply.result.isError -or $hintCandidate.Count -ne 1 -or $hintCandidate[0].relativePath -ne 'Candidate.exe' -or $hintCandidate[0].runtimeHints.dotNet.kind -ne 'shared_frameworks' -or $hintCandidate[0].runtimeHints.dotNet.frameworks[0].version -ne '8.0.2' -or $hintCandidate[0].runtimeHints.dotNet.rollForward -ne 'Disable') {
        throw 'MCP source-hints did not return candidate-local .NET evidence.'
    }
    foreach ($bad in @('--overwrite', '--mcp', 'D:/another-source')) {
        $process.StandardInput.WriteLine((@{ jsonrpc='2.0'; id=18; method='tools/call'; params=@{ name='appwrap_command'; arguments=@{ command='source-hints'; arguments=@($hintFolder, $bad); timeout_seconds=30 } } } | ConvertTo-Json -Depth 8 -Compress))
        $hintBad = Read-Response $process 18
        if (-not $hintBad.result.isError -or $hintBad.result.structuredContent.error.code -ne 'invalid_source_hints_arguments') { throw 'MCP source-hints did not reject a second argument at its command boundary.' }
    }
    if ((Get-FileHash -LiteralPath $hintExe).Hash -ne $hintExeHash -or (Get-FileHash -LiteralPath $hintConfig).Hash -ne $hintConfigHash -or @(Get-ChildItem -LiteralPath $hintFolder).Count -ne 2) { throw 'MCP source-hints changed fixture bytes or created an output file.' }

    $process.StandardInput.Close()
    if (-not $process.WaitForExit(15000)) { throw 'MCP server did not stop on EOF.' }
    if ($process.ExitCode -ne 0) { throw "MCP exited with $($process.ExitCode)." }
    Write-Host 'MCP initialize, discovery, scan, structured error, key generation, compile, signer/receipt verification, diagnostics, dry-run install, read-only migration reviews, local executable evidence, and EOF shutdown passed.'
}
finally {
    if ($null -ne $process -and -not $process.HasExited) {
        $process.Kill($true)
        $process.WaitForExit()
    }
    if (Test-Path $temporary) { Remove-Item -LiteralPath $temporary -Recurse -Force }
}
