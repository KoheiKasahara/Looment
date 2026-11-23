param(
    [Parameter(Mandatory=$true)][string] $Path,
    [Parameter(Mandatory=$true)][int] $Seconds
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationCore, WindowsBase

$player = New-Object System.Windows.Media.MediaPlayer
$player.IsMuted = $true
$run = New-Object System.Windows.Threading.DispatcherFrame
$timer = New-Object System.Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromMilliseconds(50)
$clock = [Diagnostics.Stopwatch]::StartNew()
$script:phase = 'opening'
$script:failure = $null
$script:firstPosition = 0
$script:duration = 0

$player.add_MediaOpened({
    if (!$player.HasVideo -or !$player.NaturalDuration.HasTimeSpan -or
        $player.NaturalVideoWidth -ne 1920 -or $player.NaturalVideoHeight -ne 1080) {
        $script:failure = 'unexpected native video properties'
        $run.Continue = $false
        return
    }
    $script:duration = $player.NaturalDuration.TimeSpan.TotalSeconds
    if ([Math]::Abs($script:duration - $Seconds) -gt 0.10) {
        $script:failure = 'unexpected native video duration'
        $run.Continue = $false
        return
    }
    $script:phase = 'playing'
    $player.Play()
})
$player.add_MediaFailed({
    $script:failure = 'native media open or decode failed'
    $run.Continue = $false
})
$player.add_MediaEnded({
    if ($script:phase -ne 'seeked') {
        $script:failure = 'native playback ended before observing its advancing clock'
    }
    $script:phase = 'ended'
    $run.Continue = $false
})
$timer.add_Tick({
    if ($clock.Elapsed.TotalSeconds -gt 25) {
        $script:failure = "native media timeout ($script:phase)"
        $run.Continue = $false
    } elseif ($script:phase -eq 'playing' -and $player.Position.TotalSeconds -ge 0.3) {
        $script:firstPosition = $player.Position.TotalMilliseconds
        $script:phase = 'seeked'
        $player.Position = [TimeSpan]::FromSeconds($Seconds - 0.75)
    }
})
$visual = New-Object System.Windows.Media.DrawingVisual
$drawing = $visual.RenderOpen()
$drawing.DrawVideo($player, [System.Windows.Rect]::new(0,0,96,54))
$drawing.Close()
try {
    $timer.Start()
    $player.Open([Uri]::new($Path))
    [System.Windows.Threading.Dispatcher]::PushFrame($run)
    if ($script:failure) { throw $script:failure }
    if ($script:phase -ne 'ended' -or $script:firstPosition -lt 300) {
        throw 'native playback did not reach its end event'
    }
    'Windows WPF MediaPlayer: 1920x1080, {0} s, position {1:F0} ms, sought to tail and MediaEnded' -f $script:duration,$script:firstPosition
} finally {
    $timer.Stop()
    $player.Close()
}
