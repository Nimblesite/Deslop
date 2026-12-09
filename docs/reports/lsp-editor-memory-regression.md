# Editor memory regression test

Both runs execute `scripts/reports/test_lsp_memory.py` on Deslop source `cba6d99ac84af118d8ca27dbd657e78f559fc91d` with the same allocator environment and assertions. An open editor buffer remains in the workspace throughout corpus withdrawal.

## Released VSIX 0.52.2

SHA-256 `062b0294c473fe4d2437a43ffac069b1c5a5b7833863ade2b36c57f1b3aef969`, exit status 1.

```text
edit=1 generation=2 report_bytes=139037 live_bytes=57144608
edit=2 generation=3 report_bytes=139037 live_bytes=57339376
edit=3 generation=4 report_bytes=139037 live_bytes=57534080
edit=4 generation=5 report_bytes=139037 live_bytes=57728896
edit=5 generation=6 report_bytes=139037 live_bytes=57923488
edit=6 generation=7 report_bytes=139037 live_bytes=58118080
edit=7 generation=8 report_bytes=139037 live_bytes=58312608
edit=8 generation=9 report_bytes=139037 live_bytes=58514816
edit=9 generation=10 report_bytes=139038 live_bytes=58514880
AssertionError: 1370272 not less than or equal to 278076 : live heap growth exceeded the two-report budget
AssertionError: 92946624 not less than or equal to 28039560.0 : physical footprint stayed above the one-file budget
Ran 1 test in 29.487s
FAILED (failures=2)
```

## Candidate

SHA-256 `10cbf48efa2247fd9111019e6523142edf7f3360b557cc83a1a4e4f0091a7e04`, exit status 0.

```text
edit=1 generation=2 report_bytes=139040 live_bytes=53415888
edit=2 generation=3 report_bytes=139040 live_bytes=53425504
edit=3 generation=4 report_bytes=139040 live_bytes=53435600
edit=4 generation=5 report_bytes=139040 live_bytes=53445680
edit=5 generation=6 report_bytes=139040 live_bytes=53455536
edit=6 generation=7 report_bytes=139040 live_bytes=53472432
edit=7 generation=8 report_bytes=139040 live_bytes=53482464
edit=8 generation=9 report_bytes=139040 live_bytes=53492704
edit=9 generation=10 report_bytes=139041 live_bytes=53492768
Ran 1 test in 15.938s
OK
```

## Reproduce

Set `LSP_BINARY` to either executable and run

```sh
env -u MallocSpaceEfficient MallocNanoZone=0 LSP_CORPUS_REVISION=cba6d99ac84af118d8ca27dbd657e78f559fc91d python3 scripts/reports/test_lsp_memory.py -v
```
