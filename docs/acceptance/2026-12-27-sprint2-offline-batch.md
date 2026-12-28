# Browser pool + offline recovery acceptance — 2026-12-27

Tree: `main` at the merge of #3836/#3842/#3844/#3847/#3850/#3852/#3855/#3856/#3857
(squash history; the batch spans browser pool slices 1–2c, the offline-recovery
trio, the forge credential-store tier, and SessionDelegate slice 1).
Host: the project's Linux build host xx04 (`cargo 1.101.0`, rsproxy registry) for
`cargo test --lib` / clippy / fmt; a macOS arm64 workstation (macOS 26.5.2) for
the v0.5.53 release verification and the local browser/UI test runs.
Protocol: [README](README.md). Recording note: **no screen recordings were
captured** for this batch — acceptance below rests on automated suites, build-host
gates, and one live release-artifact verification, each named per row.

## POOL-01 — resident Chrome pool (#3836)

| criterion | command | observed |
| --- | --- | --- |
| same profile reuses one instance | `cargo test --lib browser_pool` (xx04) | passes: `launches == 1` across two acquires |
| instance cap queues new profiles | `cargo test --lib browser_pool` | passes: second profile queued while the first was busy, then LRU-evicted it at the cap (`launches == 2, live == 1, shutdowns == 1`) |
| idle reclaim by a single timer | `cargo test --lib browser_pool` | passes: `live == 0, shutdowns == 1` after the idle window |
| re-acquire cancels the pending reclaim | `cargo test --lib browser_pool` | passes: instance survived, `shutdowns == 0` |
| RSS cap relaunches instead of reusing | `cargo test --lib browser_pool` | passes: `launches == 2, shutdowns == 1` |
| idle CPU ≈ 0 gate | `script/browser-idle-cpu.sh` | **not run**: the script needs a real Chrome and a live engine on one machine; not exercised in this batch. The single-parked-timer design is unit-level only. |

## POOL-02 — eval opt-in and accessibility summary (#3842/#3855)

| criterion | command | observed |
| --- | --- | --- |
| eval refuses without the switch and names it | `cargo test --lib eval_is_opt_in_and_names_the_switch_when_refused` | passes: refusal names `MIAO_BROWSER_EVAL=1`; opting in flips the gate |
| snapshot carries an accessibility skeleton | `cargo test --lib browser` (local macOS, 17 passed) | passes: empty names dropped, cap respected, missing array → empty |
| live-page accessibility content | — | **not accepted**: needs a real Chrome session against a real page; not exercised in this batch |

## POOL-03 — screenshots in the managed blob store (#3856)

| criterion | command | observed |
| --- | --- | --- |
| screenshot bytes land as a blob reference | `cargo test --lib browser` (xx04) | passes: 16 browser tests, 0 failed; reference format matches `{"blob", "bytes"}` (blob.rs unit coverage) |
| end-to-end with a real screenshot | — | **not accepted**: same real-Chrome gap as POOL-02 |

## OFFLINE-01 — outage patience and mid-stream replay (#3844/#3847)

| criterion | command | observed |
| --- | --- | --- |
| transport breaks are classified, not guessed | `cargo test --lib transport_breaks_are_classified_not_guessed` (xx04) | passes: 7 break signatures accepted; refusal and protocol errors rejected |
| outages vs refused endpoints are distinct classes | `cargo test --lib outages_and_refused_endpoints_are_distinct_classes` | passes: DNS/no-route = outage; connection refused stays a fast-fail config error |
| mid-stream replay end-to-end over a real provider stream | — | **not accepted**: the replay loop is wired for openai-chat/anthropic/responses but no loopback-provider test drives a mid-stream break yet; request-level replay is covered by the request_with_retry tests |
| outage patience waited out live (Wi-Fi blip) | — | **not accepted**: needs a real outage window; the 180 s patience and 30 s backoff stretch are parameter-level verified only |

## CREDS-01 — forge credential store tier (#3852)

| criterion | command | observed |
| --- | --- | --- |
| a stored github key answers the chain | `cargo test --lib the_store_tier_answers_a_stored_github_key` (xx04) | passes: stored key returned, GHES hosts skip the tier, other integrations ignored |
| RepoAccounts lists store rows with labels | `cargo test --lib forge` | passes (5 forge tests, 0 failed); login lookup rides the ETag cache |

## DELEGATE-01 — SessionDelegate slice 1 (#3857)

| criterion | command | observed |
| --- | --- | --- |
| full lib suite with the delegate wiring | `cargo test --lib` (xx04) | **750 passed / 0 failed** |
| clippy gate | `cargo clippy --all-targets -- -D warnings` | clean |
| delegate end-to-end (child admitted, lineage row, budget enforced) | — | **not accepted**: the delegate path has compile-level coverage and reuses the fork/admit machinery, but no test drives a real child drain yet. Slice 2 work should add that harness. |

## RELEASE-01 — v0.5.53 macOS verification (Sprint 0)

Machine: macOS arm64 workstation, release artifacts downloaded from the GitHub
release; commands and outputs captured live.

| criterion | command | observed |
| --- | --- | --- |
| archive integrity | `shasum -a 256 miao-fresh.dmg` | matches the published `miao-desktop-macos-arm64.dmg.sha256` exactly (`4aa73eb7…`) |
| signature | `codesign -vv --deep /Volumes/.../MiaoDesktop.app` | valid on disk; satisfies its Designated Requirement; TeamIdentifier `9LJ9A465L9` |
| Gatekeeper | `spctl -a -vv <app>` | accepted, `source=Notarized Developer ID` |
| staple (app) | `xcrun stapler validate <app>` | **not accepted**: no ticket stapled to the app bundle |
| staple (DMG) | `xcrun stapler validate <dmg>` | "The validate action worked!" — the DMG carries the ticket |
| TDZ startup crash | installed 0.5.52 vs 0.5.53 | 0.5.52 reproduced (`Cannot access 'Ge' before initialization`); fixed in 0.5.53 by #3818 |

The app-bundle staple gap is recorded as a finding, not a blocker: the
distribution staple lives on the DMG (the pipeline's chosen form), so first
launches from the mounted DMG are covered; a copied-out app relies on the
online notarization check.

## RELEASE-02 — v0.5.54 macOS verification (current Latest)

Same machine and commands as RELEASE-01; archive rebuilt via the 16-way ranged
download and matched against the published `.sha256`
(`27a568fd5e14854d6a7d27dc4882810c7bff8217b5f777c3b0cde88abee33dea`) exactly.

| criterion | command | observed |
| --- | --- | --- |
| version | `defaults read ... CFBundleShortVersionString` | 0.5.54 |
| signature | `codesign -vv --deep <app>` | valid; TeamIdentifier `9LJ9A465L9` |
| Gatekeeper | `spctl -a -vv <app>` | accepted, `source=Notarized Developer ID` |
| staple (DMG) | `xcrun stapler validate <dmg>` | "The validate action worked!" |
| staple (app) | `xcrun stapler validate <app>` | no ticket on the app bundle — same DMG-staple split as 0.5.53, no regression |

Conclusion: the signing/notarization/DMG-staple pipeline is stable across
consecutive releases; the app-bundle staple gap persists by design and remains
a recorded finding.

## WORKFLOW — pre-existing failures (recorded, not caused by this batch)

`pr-standards` and `pr-management` startup_fail on every run in both
`mttydev/miao` and `mttydev/mtty` (100+ consecutive, since introduction). The
alignment fix in #3834 did not clear it. Not a merge gate in either repo; the
real cause needs the Settings→Actions admin view.
