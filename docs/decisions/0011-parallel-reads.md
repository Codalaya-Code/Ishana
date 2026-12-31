# 0011: Reads without the engine

Accepted on 2026-12-31. It changes one part of [0006](./0006-server.md), where the engine thread answered every request.

## Decision

- A connection answers a `get` itself. Many connections can do so at the same time.
- The engine thread still makes every change, and still answers everything else. It locks the data for each batch of up to 64 requests, and connections read between two batches.
- A `get` goes to the engine as before
  - if the same client has an earlier request there that is not answered yet, or
  - if the engine does not finish its batch within 1 millisecond, or
  - if the server has just started, and the engine has not yet made the `onDisconnect` writes that were left from before.

## What stays true

- A client sees its own earlier writes, also when it does not wait for the answers.
- Once anyone has an answer or an event, every later read by anyone includes that change.
- In one connection, a read is never older than the events and answers before it.
- Nobody sees a batch that is half done, also if the engine fails in the middle of one.

A test checks the first three with many reads and writes at once. We also broke the first and the third on purpose, to see that the test notices.

## Why

- [The benchmarks](../benchmarks.md#reading-as-fast-as-possible) show 60% more reads a second, and more writes too when others read, because the engine has less to do.
- **Not waiting at all for the engine** was simpler, but gained almost nothing as soon as anyone wrote.
- **Waiting without a limit** was as fast, but a delete of a million values then stopped every client for about 40 milliseconds. With the limit, only the reads wait, as they did before.
- **A finished copy for readers after each batch** would need no lock. But then every write has to copy the parts of the tree it changes, which we expect to cost far more. We did not measure this.

## Consequences

- At full load with as many writes as reads, the slowest 1% of answers take about 16 milliseconds instead of 11.
- The server uses the library [parking_lot](https://github.com/Amanieu/parking_lot), because the locks in Rust's standard library cannot wait for a limited time.
- Subscribing still goes through the engine, since that changes who gets which event.
