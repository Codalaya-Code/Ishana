# 0009: Saving to disk

Accepted on 2026-12-31. It confirms the storage chosen in [0004](./0004-storage.md) and adds how it is used.

## Decision

**Storage**

- We use redb, version 5.0.1 or later. It passed every test below, so fjall is not needed.
- Each save is one redb transaction with two-phase commit.
- A new file is created under a temporary name, and renamed when it is complete.
- When the server starts, it compacts the file if that is larger than twice the data and 16 MB more. If this fails, for example on a full disk, the file stays as it is and the server starts anyway.

**Saving**

- About every 0.1 seconds, a separate thread takes the newest snapshot, finds what changed since the last save, and saves only that. The engine does not wait for the disk.
- The server answers a write at once, before it is saved. A crash or power cut can lose the last moment of writes, but never leaves half of one. A normal stop loses nothing.
- `onDisconnect` writes are saved in the same step as the data. When the server starts, it makes those that are left, because their clients are gone.
- If a save fails, the server refuses writes and keeps answering reads. It opens the file again and retries after 1 second, or after ten times as long as the last try took, up to a minute.
- If one save takes longer than 30 seconds, writes are refused until it is done.
- `onDisconnect` writes that were registered before still run during that time. They are saved with everything else as soon as that works again.
- Saving is on by default, in a folder named `ishana-data`. It can be turned off to keep data in memory only.

## Why

Tested with redb 5.0.1 on the laptop described in [the benchmarks](../benchmarks.md), with an NVMe SSD:

| Test | Result |
|---|---|
| 36,000 simulated power cuts, which lost, reordered or cut up whatever was not yet synced | Every finished save was there, and no save was there in part |
| 1,000 forced kills while writing | The same |
| 3,000 saves of 1,000 random writes and deletes each | The file stayed at 143 MB for about 35 MB of data. Compaction brought it to 43 MB |
| Saving 100 changes among a million values | 4.4 ms, and 99% within 8.1 ms |
| Saving 10,000 changes among a million values | 144 ms, so about 70,000 changes a second |
| Opening the file and reading a million values | 0.5 seconds |

Then the same with Ishana itself, once saving was built:

| Test | Result |
|---|---|
| 6,000 simulated power cuts while saving | Always the last finished save, or the one being made, and complete |
| 1,000 forced kills with a client writing | No write was there in part, and the client never still looked online |
| Compacting a million values | From 136 to 46 MB, and the server started in 2.1 seconds instead of 1.4 |
| The [live updates benchmark](../benchmarks.md#live-updates) | 99% of events within 0.85 ms with saving, and 0.96 ms without. The difference is chance |

Then with a disk that fails:

| Test | Result |
|---|---|
| 80,000 simulated failures of a write or a sync, then more saves, then a power cut | Always the last finished save, or one that was being made, and complete |
| A real disk of 60 MB that got full while a client was writing | Writes were refused, reads went on, and writes worked again 1 second after there was space |
| A disk that did not finish a sync for 34 seconds | Writes were refused after about 30 seconds, and accepted again when it finished |
| [Writing as fast as possible](../benchmarks.md#writing-as-fast-as-possible), 5 runs each | 747,000 writes a second with this, and 740,000 before. The difference is chance |

- A save that failed may have reached the disk anyway. In 3,011 of the simulated failures it had. The file therefore counts its saves, so that the server knows what it holds before it saves the next changes. Without this, the test found wrong data.
- After a failed sync, Linux forgets what it could not write but still shows it to programs. The simulated disk does the same.
- To check the power test itself, we also ran it with a disk that ignores syncs. It found the damage in every run.
- A power cut while redb creates its file can leave one that it refuses to open. No data is lost, because there is none yet, but the server would not start again. That is why a new file gets a temporary name first.
- Two-phase commit costs about a millisecond for each save, and does not rely on checksums to notice a save that was cut off.
- Waiting for the disk before each answer would be safer, but every write would then take milliseconds. It could become a setting later.

## Consequences

- The engine can take far more writes than the disk. Many changes to one path are saved once, but if saving still falls too far behind, the server refuses writes. Saving a million new values took about 2 seconds here, so ordinary imports are far from that limit.
- The file can take several times the space of the data. While the server runs it does not shrink, so after a large delete the space comes back at the next start.
- The simulated power cuts test redb, not the disk. A disk that claims to have saved data when it has not can still lose it, so backups matter.
- These speeds are from a laptop. They have to be measured on an ordinary server disk before the release.
- A server that cannot save looks healthy to its readers. `/health` answers with status 503, so that monitoring notices.
- The power cut and kill tests are part of the server's own tests, so that every new version of redb is checked.
