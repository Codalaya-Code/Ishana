# 0010: Build for speed

Accepted on 2026-12-31.

## Decision

- Speed and concurrency come first when designs differ, as long as no saved data is at risk.
- The server uses the [mimalloc](https://github.com/microsoft/mimalloc) memory allocator on every system.
- The engine takes up to 64 requests from its queue at once.
- Release builds use link-time optimization.
- Each connection gets a read buffer of 4 KiB, not the 128 KiB that the WebSocket library uses by default.

## Why

- Connections make the values, the engine takes them over, and later frees them. Memory therefore moves between threads all the time, which musl's allocator is slow at. The downloads use musl so that one file runs on any Linux.
- We had only measured builds for one computer, which use another allocator. The downloads were about three times slower than those.
- Most messages are far smaller than 4 KiB. The small buffer was about 7% faster in our test, made no clear difference for messages of 10 to 900 KB, and takes a tenth of the memory with 10,000 clients.
- [The benchmarks](../benchmarks.md#writing-as-fast-as-possible) show what each change gives. Together, the downloads take about five times as many writes a second.

## Consequences

- An idle server uses 12 MB instead of 4. After 1,000 clients have left, it keeps about 53 MB ready for the next ones, where it used to go back to 6 MB. With a million values, it uses slightly less than before.
- mimalloc is written in C. Building the downloads needs a C compiler for musl, from the package `musl-tools` on Debian and Ubuntu.
- Release builds take longer.
- Speed has to be measured with the build that people download.
- The engine thread is the limit now. Going much further means giving it less work for each request, or letting reads go around it.
