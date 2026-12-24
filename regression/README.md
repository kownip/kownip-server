# Regression suites

One place for kownip's regression suites: tests that drive a built product from outside. `vod/` is the first
(black-box tests of the vod engine; see `vod/README.md`).

Run it from the repository root:

```sh
make vod-check                 # the suite in regression/vod
make vod-check VOD_TEST=<path> # the same suite from another folder
```

Recorded outputs (`vod/baselines/`) change in the same commit as the server code that changes them. Review that
diff like code.
