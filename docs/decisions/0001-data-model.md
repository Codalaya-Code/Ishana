# 0001: Data model

Accepted on 2026-12-29.

## Decision

**Tree**

- Children are sorted as in Firebase: whole-number keys first in number order, then the rest as text.
- `1` and `1.0` are equal, so replacing one with the other is not a change.
- Revisions start at 0. A write that changes nothing returns the current revision.

**Plain values**

- Writing below a plain value replaces it with an object. If `/a` is `5`, setting `/a/b` turns `/a` into an object.
- Deleting below a plain value does nothing. If `/a` is `5`, deleting `/a/b` leaves it as `5`.

**Arrays**

- An array is one value, with no paths inside it.
- Writing inside an array, or using `update` on one, returns an error.
- Reading inside an array returns `null`.
- Empty arrays are kept, and so are `null` and `{}` inside arrays. Key and depth limits still apply inside.

## Why

- Sorting keys as Firebase does means later queries can return results in the order Firebase users expect.
- An error on array writes stops a client from wiping a whole list by accident.
- Reads return `null` instead of an error because a client may already be watching `/list/0` when `/list` becomes an array.

## Consequences

- Browsers lose precision on whole numbers above 2^53, so the protocol document must say so.
- The engine reports each change at the highest path where a value was replaced or removed as a whole. Clients with a local copy can then apply it without knowing the rules for plain values and empty parents.
