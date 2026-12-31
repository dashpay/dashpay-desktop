# Published desktop builds: platform pins and fork migration sets (Q78 R4)

Generated 2026-11-24T23:42Z from every desktop tag (rust/Cargo.lock platform rev) and the platform tree at each pin.

| platform pin | commit date | tags | fork history versions | last refinery migration |
|---|---|---|---|---|
| 03200c83fc09f7f3b52ff48a3b679820e09e4324 | 2026-11-08 | 22 | {1} | V018 |
| 0608d96bd3ec75979067a51e9b0a345e284e4d4f | 2026-11-07 | 1 | {1} | V018 |
| 08d1eb704774f49266cc31056085faa28b1b3c48 | 2026-11-19 | 4 | {1} | V018 |
| 0c4620f16d30cfc901a250cfffef188054e3c799 | 2026-11-07 | 1 | {1} | V018 |
| 1046e8999ba93f7a6e7fec0bb45cfb6d4173ad09 | 2026-11-23 | 9 | {1,2,3} | V018 |
| 1050b954e336be8ba20d531a4128636d9965a35e | 2026-11-11 | 5 | {1} | V018 |
| 15da8553074c89a7a179e6a397c967d1855223d1 | 2026-11-22 | 21 | {1,2,3} | V018 |
| 2ce6aae74226a7b78a5d1a977dd2ee6e273740d5 | 2026-11-05 | 4 | {1} | V018 |
| 373342cb380c407e0f1d910b8575e8c3c218680c | 2026-11-20 | 32 | {1,2,3} | V018 |
| 5e74bd8c82e21d596457bbb8d79c918e8433df26 | 2026-11-06 | 1 | {1} | V018 |
| 72d0a3e74c82d88ab1db0b3761f081c60b7bddc3 | 2026-11-11 | 18 | {1} | V018 |
| 8411b4e1d54f804fe38beb4ad84e04726e874689 | 2026-11-06 | 1 | {1} | V018 |
| 883830527772c1f6d0c294af9c869716a1a44638 | 2026-11-06 | 1 | {1} | V018 |
| 9cbd5eef29662ed43a94a9ee9270c86c2ec991c0 | 2026-11-23 | 8 | {1,2,3} | V018 |
| 9df84d418ba5e5b3c7353bfa0247d115e9110429 | 2026-11-19 | 28 | {1} | V018 |
| c5917e6bd5a9ae8e4f3d6a51cbec08f7aeb68cb0 | 2026-11-23 | 17 | {1,2,3} | V018 |
| dc0c946307f7ac14a2b8e50479b178e67123cbc1 | 2026-10-29 | 21 | {1} | V018 |

# 1.0 releases: platform pins and refinery migrations

From `git tag` and each tag's `rust/Cargo.lock`, 2026-12-31: every tag from v1.0.0-rc.1 on. The fork's own
history table is no longer written; a store brought from 0.x keeps it (`dw_fork_schema_history`, renamed
`_retired` at the second start). All eight pins have the same `migrations/` tree (`9222d11ff6`), V001 to V027,
and apply it in one transaction, so no release left a store that stops between 18 and 27.

| pin | first tag | tags | release | last refinery migration |
|---|---|---|---|---|
| 7f0a1b0c378c | v1.0.0-rc.1 | 13 | | V027 |
| f91a62bdb214 | v1.0.0-rc.13 | 24 | | V027 |
| 5c86e7d5fc87 | v1.0.0-rc.37 | 4 | | V027 |
| 22720f205a46 | v1.0.0-rc.41 | 3 | | V027 |
| 019555a03286 | v1.0.0-rc.44 | 23 | v1.0.0 | V027 |
| fba1ead823a1 | v1.0.1-rc.2 | 1 | | V027 |
| ee2ffd000b30 | v1.0.1-rc.3 | 2 | | V027 |
| 5ababe452b87 | v1.0.1 | 8 | v1.0.1, v1.0.2; latest v1.0.3-rc.2 | V027 |
