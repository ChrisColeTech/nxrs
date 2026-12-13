# IOS-FIRST — Odyssey on the iPad (8a51e5a)

Plan before code: preserve the installed app's Documents and collect guest stacks,
waits and service traces first. Resolve the blocking frames against the normal
NSP build and test the causal correction. Check the shader and font warnings
against the execution path. Expected files: this wave, OS services or runtime
synchronisation as indicated by stacks, graphics shader storage if implicated,
and tests. No ledger edits.

Use only the original Super Mario Odyssey v0 NSP recorded in IOS-A64. Release-test
changed crates, cross-build the iOS front end, rebuild with nxrs-build, re-sign
using the supplied matching profile, install over the app, inspect device logs,
threads, memory and NXRS_SHOTS, restore the original environment and preserve saves.
