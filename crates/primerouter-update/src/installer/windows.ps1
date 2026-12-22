# Maintained installation-only helper. The owner-authorized Rust core has already
# downloaded and verified the package; this process never downloads or selects sources.
param([Parameter(Mandatory=$true)][string]$RequestPath,
      [Parameter(Mandatory=$true)][string]$RequestSha256)
$ErrorActionPreference = 'Stop'
# Bind the exact Rust-verified request transport and deny writes/deletes while
# the helper consumes it. WinPS 5.1 must explicitly decode BOM-less UTF-8.
$requestLease = [IO.File]::Open($RequestPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
$transport = New-Object IO.MemoryStream
$requestLease.CopyTo($transport)
$requestBytes = $transport.ToArray()
$transport.Dispose()
$sha = [Security.Cryptography.SHA256]::Create()
$requestDigest = ([BitConverter]::ToString($sha.ComputeHash($requestBytes))).Replace('-', '').ToLowerInvariant()
if ($requestDigest -cne $RequestSha256) { throw 'Installation request changed after authorization' }
$request = [Text.Encoding]::UTF8.GetString($requestBytes) | ConvertFrom-Json
$resultPath = [IO.Path]::ChangeExtension($RequestPath, 'result.json')
$processPath = [IO.Path]::ChangeExtension($RequestPath, 'process.json')
$lockPath = [IO.Path]::Combine($request.installRoot, '.update.lock')
$stage = $null
$lease = $null
$packageLease = $null
$launched = $null
$mutationStarted = $false
$installerExitCode = $null
$outcome = 'FAILED'
$detail = $null

function Now-Millis { return [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }
function Start-Program([string]$file, [string]$arguments) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $file
    $info.Arguments = $arguments
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.WorkingDirectory = [IO.Path]::GetDirectoryName($file)
    return [Diagnostics.Process]::Start($info)
}
function Write-Result([string]$state, [string]$message) {
    $launchedPid = if ($null -ne $launched) { $launched.Id } else { $null }
    $result = @{operationId=$request.operationId; outcome=$state; failure=$null; detail=$message;
        launchedPid=$launchedPid; completedAt=(Now-Millis); mutationStarted=$mutationStarted; installerExitCode=$installerExitCode} | ConvertTo-Json -Depth 8 -Compress
    $temporary = $resultPath + '.tmp'
    [IO.File]::WriteAllText($temporary, $result, (New-Object Text.UTF8Encoding($false)))
    if ([IO.File]::Exists($resultPath)) { [IO.File]::Replace($temporary, $resultPath, $null) }
    else { [IO.File]::Move($temporary, $resultPath) }
}

function Is-Ready {
    if (-not (Test-Path -LiteralPath $request.readyPath -PathType Leaf)) { return $false }
    try {
        $ready = Get-Content -LiteralPath $request.readyPath -Raw -Encoding UTF8 | ConvertFrom-Json
        return $ready.operationId -ceq $request.operationId -and $ready.version -ceq $request.version -and
            [long]$ready.readyAt -ge [long]$request.startedAt -and [int]$ready.pid -eq $launched.Id -and -not $launched.HasExited
    } catch { return $false }
}
try {
    [void][Guid]::Parse($request.operationId)
    foreach ($path in @($RequestPath, $request.packagePath, $request.destinationPath, $request.installRoot, $request.readyPath, $request.handoffPath)) {
        if (-not [IO.Path]::IsPathRooted($path)) { throw 'Installation paths must be absolute' }
    }
    $target = Get-Item -LiteralPath $request.destinationPath
    if ($target.PSIsContainer -or ($target.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Destination must be a real executable' }
    if ($request.targetOs -cne 'windows' -or $request.distributionKind -notin @('STANDALONE','DESKTOP')) { throw 'Unsupported Windows installation target' }
    [void][IO.Directory]::CreateDirectory($request.installRoot)
    for ($attempt = 0; $attempt -lt 2; $attempt++) {
        try {
            $lease = [IO.File]::Open($lockPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read)
            break
        } catch {
            if (-not (Test-Path -LiteralPath $lockPath)) { throw }
            $owner = Get-Content -LiteralPath $lockPath -Raw -Encoding UTF8 | ConvertFrom-Json
            if (Get-Process -Id $owner.installerPid -ErrorAction SilentlyContinue) { throw 'Another installation is active' }
            Remove-Item -LiteralPath $lockPath -Force
        }
    }
    if ($null -eq $lease) { throw 'Could not acquire installation lease' }
    $metadata = @{operationId=$request.operationId; installerPid=$PID; createdAt=(Now-Millis)} | ConvertTo-Json -Compress
    $metadataBytes = [Text.Encoding]::UTF8.GetBytes($metadata)
    $lease.Write($metadataBytes, 0, $metadataBytes.Length)
    $lease.Flush($true)

    # Rust already checked the self-owned signature. Check the immutable bound
    # digest again while denying writes/deletes to the bytes tar/NSIS will read.
    $packageLease = [IO.File]::Open($request.packagePath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    if ($packageLease.Length -ne [long]$request.sizeBytes) { throw 'Verified package size changed' }
    $packageDigest = ([BitConverter]::ToString($sha.ComputeHash($packageLease))).Replace('-', '').ToLowerInvariant()
    if ($packageDigest -cne $request.sha256.ToLowerInvariant()) { throw 'Verified package digest changed' }
    $parent = [IO.Path]::GetDirectoryName($request.destinationPath)
    $stage = [IO.Path]::Combine($parent, ('.primerouter-update-' + $request.operationId))
    if (Test-Path -LiteralPath $stage) { throw 'Installation staging already exists' }
    [void][IO.Directory]::CreateDirectory($stage)
    if ($request.distributionKind -ceq 'STANDALONE') {
        if ($request.packageFormat -cne 'tar.gz') { throw 'CLI releases require tar.gz' }
        $payloadName = switch ($request.product) {
            'USER_CLIENT' { 'PrimeRouter CLI.exe' }
            'PARTNER_CLIENT' { 'PrimeRouter Partner CLI.exe' }
            default { throw 'Unknown product' }
        }
        $tar = [IO.Path]::Combine($env:SystemRoot, 'System32\tar.exe')
        $members = @(& $tar -tzf $request.packagePath)
        if ($LASTEXITCODE -ne 0 -or $members.Count -ne 1 -or $members[0] -cne $payloadName) { throw 'CLI archive must contain only its canonical executable' }
        & $tar -xzf $request.packagePath -C $stage
        if ($LASTEXITCODE -ne 0) { throw 'CLI extraction failed' }
        $payload = [IO.Path]::Combine($stage, $payloadName)
        $item = Get-Item -LiteralPath $payload
        if ($item.PSIsContainer -or $item.Length -eq 0 -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'CLI payload must be a real executable' }
    } elseif ($request.packageFormat -cne 'nsis') {
        throw 'Desktop releases require the signed native NSIS package'
    }

    # Core/shell handoff exits the original process; this helper never replaces
    # itself and never forcibly terminates a new application showing recovery UI.
    [IO.File]::WriteAllText($request.handoffPath, $request.operationId, (New-Object Text.UTF8Encoding($false)))
    $original = Get-Process -Id $request.currentPid -ErrorAction SilentlyContinue
    if ($null -ne $original -and -not $original.WaitForExit(45000)) { throw 'Original Client did not finish shutdown' }
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($request.readyPath))
    Remove-Item -LiteralPath $request.readyPath -Force -ErrorAction SilentlyContinue
    $env:PRIMEROUTER_UPDATE_READY_FILE = $request.readyPath
    $env:PRIMEROUTER_UPDATE_OPERATION_ID = $request.operationId
    if ($request.distributionKind -ceq 'STANDALONE') {
        $mutationStarted = $true
        [IO.File]::Replace($payload, $request.destinationPath, $null, $true)
    } else {
        # NSIS requires /D=... last, without extra quotes, including paths with spaces.
        # Do not pass /R: start the application ourselves with its correlated ready signal.
        $mutationStarted = $true
        $installer = Start-Program $request.packagePath ('/S /UPDATE /D=' + $parent)
        if (-not $installer.WaitForExit(600000)) {
            Write-Result 'PENDING_CONFIRMATION' 'NSIS is still running; installation must be confirmed, not replayed'
            # Keep observing the same OS installation. Never start it a second
            # time, and replace the pending record only with its actual exit fact.
            $installer.WaitForExit()
        }
        $installerExitCode = $installer.ExitCode
        if ($installer.ExitCode -in @(1641,3010)) {
            $outcome = 'PENDING_CONFIRMATION'
            throw 'Windows requires a restart before installation can be confirmed'
        }
        if ($installer.ExitCode -ne 0) { throw ('NSIS failed with exit code ' + $installer.ExitCode) }
    }
    $launched = Start-Program $request.destinationPath ''
    $deadline = (Now-Millis) + 120000
    $outcome = 'PENDING_CONFIRMATION'
    while ((Now-Millis) -lt $deadline) {
        if (Is-Ready) {
            Start-Sleep -Milliseconds 500
            if (Is-Ready) { $outcome = 'COMPLETED'; break }
        }
        if ($launched.HasExited) { $outcome = 'FAILED'; throw ('Updated Client exited before readiness: ' + $launched.ExitCode) }
        Start-Sleep -Milliseconds 200
    }
    if ($outcome -ceq 'PENDING_CONFIRMATION') { $detail = 'Updated Client is still running without a ready acknowledgement' }
} catch {
    $detail = $_.Exception.Message
    # Pending OS work and a living unconfirmed GUI are not fabricated failures.
    if ($outcome -cne 'PENDING_CONFIRMATION') { $outcome = 'FAILED' }
} finally {
    Write-Result $outcome $detail
    if ($null -ne $packageLease) { $packageLease.Dispose() }
    $requestLease.Dispose()
    $sha.Dispose()
    if ($null -ne $lease) { $lease.Dispose(); Remove-Item -LiteralPath $lockPath -Force -ErrorAction SilentlyContinue }
    if ($null -ne $stage) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
}
