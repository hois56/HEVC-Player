param(
    [string]$Player = "$PSScriptRoot\..\target\publish\HEVCPlayer\HEVCPlayer.exe",
    [int]$Runs = 5,
    [string]$OpenOnly
)
# Use an unobscured desktop. Sample the rendered player, not just decoder timestamps.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\player-window-probe.ps1"
if (!('FrameProbe' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class FrameProbe {
    [StructLayout(LayoutKind.Sequential)] struct Rect {public int x,y,w,h;}
    [DllImport("user32")] static extern bool GetClientRect(IntPtr hwnd, out Rect r);
    [DllImport("user32")] static extern bool ClientToScreen(IntPtr hwnd, ref Rect origin);
    [DllImport("user32")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32")] static extern IntPtr WindowFromPoint(long point);
    [DllImport("user32")] static extern IntPtr GetAncestor(IntPtr hwnd,uint flags);
    [DllImport("user32")] static extern bool SetWindowPos(IntPtr hwnd,IntPtr after,int x,int y,int w,int h,uint flags);
    public static void ShowProbe(IntPtr hwnd) {
        // The fixture must not sample another application on a busy desktop.
        SetWindowPos(hwnd,new IntPtr(-1),0,0,0,0,0x13);
    }
    [DllImport("user32")] static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32")] static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
    [DllImport("gdi32")] static extern uint GetPixel(IntPtr dc, int x, int y);
    public static int Sample(IntPtr hwnd,int x,int y) {
        Rect r;
        if (!GetClientRect(hwnd,out r)) return -1;
        ClientToScreen(hwnd,ref r);
        int sx=r.x+r.w*x/100, sy=r.y+r.h*y/100;
        if (GetAncestor(WindowFromPoint(((long)sy<<32)|(uint)sx),2)!=hwnd) return -1;
        var dc=GetDC(IntPtr.Zero);
        try {return (int)GetPixel(dc,sx,sy);}
        finally {ReleaseDC(IntPtr.Zero,dc);}
    }
}
'@
}
$root = Join-Path $PSScriptRoot '..\test-results\playback'
$null = New-Item -ItemType Directory -Path $root -Force
if ($OpenOnly) {
    # Read VLC's decoder wait separately from DWM presentation. Its log
    # can be block buffered when stderr is a pipe, so time no pipe reads.
    foreach ($i in 1..$Runs) {
        $start = [Diagnostics.ProcessStartInfo]::new((Resolve-Path -LiteralPath $Player).Path)
        $start.UseShellExecute = $false
        $start.RedirectStandardError = $true
        $start.Environment['LOCALAPPDATA'] = Join-Path $root 'profile'
        $start.Environment['VLC_VERBOSE'] = '2'
        $start.ArgumentList.Add((Resolve-Path -LiteralPath $OpenOnly).Path)
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $process = [Diagnostics.Process]::Start($start)
        try {
            $log = $process.StandardError.ReadToEndAsync()
            do {
                $window = [PlayerWindowProbe]::Find($process.Id)
                if ($window -ne [IntPtr]::Zero -and [PlayerWindowProbe]::HasVideoSurface($window)) { break }
                [Threading.Thread]::Sleep(5)
            } while (!$process.HasExited -and $watch.ElapsedMilliseconds -lt 10000)
            $surface = $watch.ElapsedMilliseconds
            Start-Sleep -Milliseconds 1200
        } finally {
            $window = [PlayerWindowProbe]::Find($process.Id)
            if ($window -ne [IntPtr]::Zero) { $null = [PlayerWindowProbe]::PostMessage($window,0x10,0,0) }
            if (!$process.WaitForExit(3000)) { $process.Kill() }
            $process.Dispose()
        }
        if (!$log.Wait(5000) -or $log.Result -notmatch 'Decoder wait done in (\d+) ms') {
            throw 'VLC did not report a decoder wait'
        }
        [pscustomobject]@{Run=$i; SurfaceMs=$surface; DecoderWaitMs=[int]$Matches[1]}
    }
    return
}
$video = Join-Path $root 'portrait-hevc.mp4'
if (!(Test-Path -LiteralPath $video)) {
    & "$PSScriptRoot\..\runtime\ffmpeg\ffmpeg.exe" -v error -f lavfi -i "nullsrc=size=360x640:rate=30,geq=lum='if(lt(N,135),75,165)+mod(N,4)*12':cb=128:cr=128" -t 12 -c:v libx265 -preset ultrafast -x265-params 'log-level=error:keyint=60' -an $video
    if ($LASTEXITCODE) {throw 'Could not generate HEVC fixture'}
}
function Send-PlayerKey([int]$Key) {
    if (![PlayerWindowProbe]::PostMessage($window,0x100,$Key,1)) {throw 'Could not deliver key'}
}
function Wait-Frame([int]$Low, [int]$High, [int]$Except = -100) {
    do {
        $pixel = [FrameProbe]::Sample($window,48,43)
        $red = $pixel -band 255
        if ($Except -ge 0 -and $pixel -eq 0) { $script:blankSamples++ }
        if ($red -ge $Low -and $red -le $High -and [math]::Abs($red-$Except) -gt 5 -and
            [math]::Abs(($pixel -shr 16)-$red) -le 5) {return $watch.ElapsedMilliseconds}
        [Threading.Thread]::Sleep(3)
    } while ($watch.ElapsedMilliseconds -lt 6000)
    if ($pixel -eq -1) { throw 'Probe window is obscured or desktop is locked' }
    throw "Timed out waiting for level $Low to $High (pixel $pixel)"
}
function Measure-Margins {
    $bad = 0
    $colors = @{}
    foreach ($x in 4,12,22,78,88,96) {
        foreach ($y in 18,37,50,64,80) {
            $color = [FrameProbe]::Sample($window,$x,$y)
            $colors[$color.ToString("X6")]++
            if ($color -ne 0) {$bad++}
        }
    }
    Write-Verbose ($colors | ConvertTo-Json -Compress)
    return $bad
}
$context = [FrameProbe]::SetThreadDpiAwarenessContext(-4)
try {
foreach ($i in 1..$Runs) {
    $start = [Diagnostics.ProcessStartInfo]::new((Resolve-Path $Player).Path)
    $start.UseShellExecute = $false
    $start.Environment['LOCALAPPDATA'] = Join-Path $root 'profile'
    $start.ArgumentList.Add($video)
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($start)
    try {
        do {
            $window = [PlayerWindowProbe]::Find($process.Id)
            if ($window -ne [IntPtr]::Zero) {break}
            [Threading.Thread]::Sleep(3)
        } while (!$process.HasExited -and $watch.ElapsedMilliseconds -lt 6000)
        [FrameProbe]::ShowProbe($window)
        $first = Wait-Frame 50 125
        $color = [FrameProbe]::Sample($window,48,43) -band 255
        $script:blankSamples = 0
        $motion = Wait-Frame 50 125 $color
        $blank = $script:blankSamples
        Write-Verbose "First $first"
        Start-Sleep -Milliseconds 400
        Send-PlayerKey 32
        Start-Sleep -Milliseconds 250
        $still = [FrameProbe]::Sample($window,48,43) -band 255
        Start-Sleep -Milliseconds 110
        if ($still -ne ([FrameProbe]::Sample($window,48,43) -band 255)) {throw 'Pause did not hold'}
        $watch.Restart()
        Send-PlayerKey 32
        $resume = Wait-Frame 50 125 $still
        Write-Verbose "Resume $resume"
        Start-Sleep -Milliseconds 200
        $watch.Restart()
        Send-PlayerKey 39
        $forward = Wait-Frame 155 230
        Write-Verbose "Forward $forward"
        Start-Sleep -Milliseconds 350
        $watch.Restart()
        Send-PlayerKey 37
        $back = Wait-Frame 50 125
        Write-Verbose "Back $back"
        $bad = Measure-Margins
        foreach ($key in 122,27) {
            Send-PlayerKey $key
            Start-Sleep -Milliseconds 300
            $bad += Measure-Margins
        }
        [pscustomobject]@{Run=$i; FirstMs=$first; MotionMs=$motion; BlankSamples=$blank; ResumeMs=$resume; ForwardMs=$forward; BackMs=$back; NonBlackOf90=$bad}
    } finally {
        if ($window -ne [IntPtr]::Zero) { $null = [PlayerWindowProbe]::PostMessage($window,0x10,0,0) }
        if (!$process.WaitForExit(5000)) {$process.Kill()}
        $process.Dispose()
    }
}
} finally { $null = [FrameProbe]::SetThreadDpiAwarenessContext($context) }
