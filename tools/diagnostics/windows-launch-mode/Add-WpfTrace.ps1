#requires -Version 7.2
param([Parameter(Mandatory)][string] $ReceiptCheckout)

. "$PSScriptRoot\..\..\dev\LocalBuild.ps1"
$receipt = Assert-LocalPath $ReceiptCheckout
$revision = & git -C $receipt rev-parse HEAD
if ($LASTEXITCODE -ne 0 -or $revision -notlike 'c7c0801*') {
    throw 'Use a detached receipt checkout at the recorded #42 head c7c0801.'
}
$branch = & git -C $receipt branch --show-current
if ($LASTEXITCODE -ne 0 -or $branch) { throw 'The receipt checkout must be detached.' }
$changes = & git -C $receipt status --porcelain
if ($LASTEXITCODE -ne 0 -or $changes) { throw 'The receipt checkout must be clean.' }

# Prepare every replacement before any write. These exact boundaries are versioned with the receipt.
$replacements = @{}
function Replace-Once([string] $File, [string] $Before, [string] $After) {
    $target = Assert-LocalPath (Join-Path $receipt $File)
    $contents = if ($replacements.ContainsKey($target)) { $replacements[$target] } else {
        [IO.File]::ReadAllText($target).Replace("`r`n", "`n")
    }
    if ([regex]::Matches($contents, [regex]::Escape($Before)).Count -ne 1) {
        throw "Unexpected receipt boundary in $File."
    }
    $replacements[$target] = $contents.Replace($Before, $After)
}

$hostFile = 'desktop/windows/HostProcess.cs'
Replace-Once $hostFile '        string directory = AppContext.BaseDirectory;' @'
        using var trace = Momentia.Diagnostics.ModeTimeline.Begin("host-launch");
        string directory = AppContext.BaseDirectory;
'@
Replace-Once $hostFile '            return new HostProcess(start(settings) ?? throw new HostFault("host_unavailable"));' @'
            Process child;
            using (Momentia.Diagnostics.ModeTimeline.Begin("host-direct-start"))
                child = start(settings) ?? throw new HostFault("host_unavailable");
            return new HostProcess(child);
'@
$privacy = 'pocs/native-preview/ProcessPrivacy.cs'
$validation = '    internal static bool ValidateDumpDestination(string executableName, bool testRejectRemoteDestination = false)'
Replace-Once $privacy "$validation`n    {" @'
    internal static bool ValidateDumpDestination(string executableName, bool testRejectRemoteDestination = false)
    {
        using var trace = Momentia.Diagnostics.ModeTimeline.Begin("dump-validation");
'@
Replace-Once $privacy @'
        int status = RegGetValueW(new IntPtr(unchecked((int)0x80000002)), key, DumpFolderValue,
            ReadRegistry64 | NoExpansion | OnlyStrings, out RegistryValueKind kind, buffer, ref bytes);
'@ @'
        int status;
        RegistryValueKind kind;
        using (Momentia.Diagnostics.ModeTimeline.Begin("registry-value-read"))
            status = RegGetValueW(new IntPtr(unchecked((int)0x80000002)), key, DumpFolderValue,
                ReadRegistry64 | NoExpansion | OnlyStrings, out kind, buffer, ref bytes);
'@
$localAcceptance = 'desktop/windows/tests/LocalSourceAcceptance.cs'
Replace-Once $localAcceptance @'
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow
'@ @'
        using var trace = automatic ? Momentia.Diagnostics.ModeTimeline.Start() : null;
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var window = new MainWindow
'@
$dialogAcceptance = 'desktop/windows/tests/DialogAcceptance.cs'
Replace-Once $dialogAcceptance @'
        internal void MarkModal(bool active) => Volatile.Write(ref _modal, active ? 1 : 0);
        internal void SetPhase(string phase) => Volatile.Write(ref _phase, phase);
'@ @'
        private Momentia.Diagnostics.ModeTimeline.Scope _panelTrace;
        private Momentia.Diagnostics.ModeTimeline.Scope _phaseTrace;

        internal void MarkModal(bool active)
        {
            if (active) _panelTrace = Momentia.Diagnostics.ModeTimeline.Begin("managed-panel");
            else { _panelTrace.Dispose(); _panelTrace = default; }
            Volatile.Write(ref _modal, active ? 1 : 0);
        }
        internal void SetPhase(string phase)
        {
            _phaseTrace.Dispose();
            _phaseTrace = Momentia.Diagnostics.ModeTimeline.Begin(phase);
            Volatile.Write(ref _phase, phase);
        }
'@
Replace-Once $dialogAcceptance '            _sampler.Dispose();' @'
            _sampler.Dispose();
            _panelTrace.Dispose();
            _phaseTrace.Dispose();
'@
$sampler = Join-Path $receipt 'desktop/windows/ModeTimeline.cs'
if (Test-Path -LiteralPath $sampler) { throw 'The receipt sampler already exists.' }
foreach ($entry in $replacements.GetEnumerator()) {
    [IO.File]::WriteAllText($entry.Key, $entry.Value)
}
[IO.File]::Copy((Join-Path $PSScriptRoot 'ModeTimeline.cs'), $sampler, $false)
