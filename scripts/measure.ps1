# 起動、履歴の読み込み、スクロールの速さとメモリを測る。
# 使い方: powershell -File scripts\measure.ps1 <リポジトリのパス>
# 計測中はウィンドウを隠したり最小化したりしないこと (描画が止まり、値が出ない)。
param([Parameter(Mandatory)][string]$Repo, [int]$TimeoutSeconds = 60,
    [string]$Exe)

if (-not $Exe) { $Exe = Join-Path $PSScriptRoot '..\target\release\yalgi.exe' }

$out = Join-Path ([IO.Path]::GetTempPath()) "yalgi-bench-$PID.txt"
$process = Start-Process $Exe -ArgumentList "`"$Repo`"", '--bench', "`"$out`"" -PassThru
try {
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while (-not (Test-Path $out)) {
        if ($process.HasExited) { throw "yalgi が終了しました (コード $($process.ExitCode))" }
        if ((Get-Date) -gt $deadline) { throw "$TimeoutSeconds 秒以内に終わりませんでした" }
        Start-Sleep -Milliseconds 100
    }
    Start-Sleep -Seconds 2
    Get-Content $out
    $process.Refresh()
    $id = $process.Id
    # タスクマネージャーの「メモリ」と同じ値
    $private = (Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$id").WorkingSetPrivate
    $gpu = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory |
        Where-Object Name -like "pid_${id}_*"
    '{0}: private_ws={1:N1}MB commit={2:N1}MB peak_commit={3:N1}MB gpu_dedicated={4:N1}MB gpu_shared={5:N1}MB' -f `
        (Split-Path $Repo -Leaf), ($private / 1MB), ($process.PrivateMemorySize64 / 1MB), ($process.PeakPagedMemorySize64 / 1MB),
        (($gpu | Measure-Object DedicatedUsage -Sum).Sum / 1MB), (($gpu | Measure-Object SharedUsage -Sum).Sum / 1MB)
}
finally {
    if (-not $process.HasExited) { Stop-Process -Id $process.Id }
    Remove-Item $out -ErrorAction SilentlyContinue
}
