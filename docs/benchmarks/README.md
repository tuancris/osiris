# Reproduce the Windows project benchmarks

The [README](../../README.md#-the-numbers) reports Osiris v0.2.1 on Windows 11 Pro build 26300, AMD Ryzen 5 5500U, 23.4 GiB usable RAM. Python 3.10.11 and psutil 7.2.2 ran the measurements. The release executable matched the installed copy byte for byte (SHA-256 `ffef18f11c2b364c590e99ea6622525d6d12c1aaa36700ff39275c037dd8abbc`). An existing Osiris session stayed open during the test. Its memory is excluded.

## Workloads

- [Folder results](folder.csv) open the repository root with no requested tab.
- [Editor results](editor.csv) open the same root with a specific file from [the workload list](../../packaging/windows/project_bench.py). The harness checks that the visible window title contains both project and filename.

Each CSV contains six rounds of six separate launches. Round 0 records the initial pass. Rounds 1 through 5 supply the median of each metric independently. The order rotates by one project per round. The folder series ran first. OS caches were left intact, so even round 0 is not a controlled cold start.

The timer starts immediately before CreateProcessW. The script polls every 5 ms on a private desktop for a visible window owned by the new PID with the expected title. This measures when Windows exposes the project window. First paint, input latency, indexing completion and language-server readiness have separate timelines.

Three seconds later, the script checks the title again and samples that PID once. Working set (RSS) includes shared resident pages. Private bytes measure committed private memory, including pages that may be nonresident. **Do not add the two columns.** Neither measures peak usage. Each launch uses fresh APPDATA, LOCALAPPDATA and OSIRIS_DATA directories. The harness terminates only the process it launched after sampling.

These are small source checkouts. No dependency installation, build, application server, debugger or test suite is part of the workload. Child processes are outside the measurements. A large monorepo, installed dependencies, restored tabs and language tooling can change results.

## Run locally

Use PowerShell from the Osiris repository root with Git, Python and a release build including its adjacent DLLs. Use a fresh checkout directory. Review the source projects before opening them.

```powershell
python -m pip install psutil==7.2.2
$root = "target/bench-replay"
New-Item -ItemType Directory -Path $root -ErrorAction Stop
$repos = @{
    'spring-petclinic' = 'spring-projects/spring-petclinic'
    laravel = 'laravel/laravel'
    gin = 'gin-gonic/gin'
    express = 'expressjs/express'
    flask = 'pallets/flask'
    ripgrep = 'BurntSushi/ripgrep'
}
Import-Csv docs/benchmarks/folder.csv | Where-Object round -eq 0 | ForEach-Object {
    $path = Join-Path $root $_.project
    git init -q $path
    git -C $path remote add origin "https://github.com/$($repos[$_.project]).git"
    git -C $path fetch --depth 1 origin $_.commit
    git -C $path checkout -q --detach FETCH_HEAD
}
python packaging/windows/project_bench.py target/release/osiris.exe $root | Set-Content -Encoding ascii "$root/folder.csv"
python packaging/windows/project_bench.py target/release/osiris.exe $root --editor | Set-Content -Encoding ascii "$root/editor.csv"
```
