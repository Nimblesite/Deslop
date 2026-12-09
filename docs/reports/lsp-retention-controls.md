# Memory retained across Deslop edits on macOS

Each run started a fresh server on the same arm64 host running macOS 26.7.1, with Deslop input revision `cba6d99ac84af118d8ca27dbd657e78f559fc91d` and `MallocNanoZone=0`. The history probe checks the analysed buffer version on every edit and requests a delta from eight edits earlier.

## VSIX 0.52.2 · lsp_report_history · MallocSpaceEfficient 1

Binary SHA-256 `062b0294c473fe4d2437a43ffac069b1c5a5b7833863ade2b36c57f1b3aef969`. To reproduce, point `binary` to this executable and run

```sh
env MallocSpaceEfficient=1 MallocNanoZone=0 python3 scripts/reports/lsp_report_history.py --binary "$binary" --revision cba6d99ac84af118d8ca27dbd657e78f559fc91d
```

```text
edit=1 generation=2 report_bytes=139053 live_bytes=57181200
edit=2 generation=3 report_bytes=139053 live_bytes=57378800
edit=3 generation=4 report_bytes=139053 live_bytes=57573392
edit=4 generation=5 report_bytes=139053 live_bytes=57769232
edit=5 generation=6 report_bytes=139053 live_bytes=57964960
edit=6 generation=7 report_bytes=139053 live_bytes=58161648
edit=7 generation=8 report_bytes=139053 live_bytes=58356112
edit=8 generation=9 report_bytes=139053 live_bytes=58558256
edit=9 generation=10 report_bytes=139054 live_bytes=58558320
FAIL: live growth 1,377,120 B, two-report budget 278,108 B
```

## Candidate · lsp_report_history · MallocSpaceEfficient 1

Binary SHA-256 `fb21bfa1fb877e5197611f5b1cde239534b1dfdf5724c81438ef2c10e8999f3f`. To reproduce, point `binary` to this executable and run

```sh
env MallocSpaceEfficient=1 MallocNanoZone=0 python3 scripts/reports/lsp_report_history.py --binary "$binary" --revision cba6d99ac84af118d8ca27dbd657e78f559fc91d
```

```text
edit=1 generation=2 report_bytes=139056 live_bytes=53462672
edit=2 generation=3 report_bytes=139056 live_bytes=53474464
edit=3 generation=4 report_bytes=139056 live_bytes=53484320
edit=4 generation=5 report_bytes=139056 live_bytes=53494400
edit=5 generation=6 report_bytes=139056 live_bytes=53504256
edit=6 generation=7 report_bytes=139056 live_bytes=53521152
edit=7 generation=8 report_bytes=139056 live_bytes=53531008
edit=8 generation=9 report_bytes=139056 live_bytes=53543408
edit=9 generation=10 report_bytes=139057 live_bytes=53543536
PASS: live growth 80,864 B, two-report budget 278,114 B
```

## Candidate · lsp_heap_return · MallocSpaceEfficient 0

Binary SHA-256 `fb21bfa1fb877e5197611f5b1cde239534b1dfdf5724c81438ef2c10e8999f3f`. To reproduce, point `binary` to this executable and run

```sh
env MallocSpaceEfficient=0 MallocNanoZone=0 python3 scripts/reports/lsp_heap_return.py --binary "$binary" --revision cba6d99ac84af118d8ca27dbd657e78f559fc91d
```

```text
# LSP memory return

Deslop source `cba6d99ac84af118d8ca27dbd657e78f559fc91d`, binary SHA-256 `fb21bfa1fb877e5197611f5b1cde239534b1dfdf5724c81438ef2c10e8999f3f`.

Allocator environment: MallocNanoZone=`0`, MallocSpaceEfficient=`0`, MallocLargeCache=`unset`, MallocAggressiveMadvise=`unset`

| State | Physical bytes | Live malloc bytes |
|---|---:|---:|
| Fresh one-file server | 4571616 | 449776 |
| After loading 353 files | 109036192 | 58284976 |
| After 9 saves | 109757088 | 53303376 |
| Same server back to one file | 122356384 | 758800 |
FAIL: 52544576 live bytes released, 117784768 physical bytes above baseline
```

## Candidate · lsp_heap_return · MallocSpaceEfficient unset

Binary SHA-256 `fb21bfa1fb877e5197611f5b1cde239534b1dfdf5724c81438ef2c10e8999f3f`. To reproduce, point `binary` to this executable and run

```sh
env -u MallocSpaceEfficient MallocNanoZone=0 python3 scripts/reports/lsp_heap_return.py --binary "$binary" --revision cba6d99ac84af118d8ca27dbd657e78f559fc91d
```

```text
# LSP memory return

Deslop source `cba6d99ac84af118d8ca27dbd657e78f559fc91d`, binary SHA-256 `fb21bfa1fb877e5197611f5b1cde239534b1dfdf5724c81438ef2c10e8999f3f`.

Allocator environment: MallocNanoZone=`0`, MallocSpaceEfficient=`unset`, MallocLargeCache=`unset`, MallocAggressiveMadvise=`unset`

| State | Physical bytes | Live malloc bytes |
|---|---:|---:|
| Fresh one-file server | 3408280 | 451200 |
| After loading 353 files | 14418472 | 58283456 |
| After 9 saves | 14205480 | 53303360 |
| Same server back to one file | 4784680 | 758784 |

PASS. Released 52544576 live bytes, with 1376400 physical bytes above baseline.
```
