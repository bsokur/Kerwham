# Design the smallest useful API

Make it difficult to ask the recorder for something invalid. A caller should be able to tell which values it borrows, which operation can fail and which state transition it requests by reading the signature.

## Choose a shape by the problem

| Need | Default choice | Recorder example |
| --- | --- | --- |
| Examine data briefly | Borrow a slice, reference or path. Accept the narrowest view the operation needs. | Inspect the header of one access unit without requiring ownership of its byte vector. |
| Change one owner | Borrow mutably for the shortest useful scope. Move ownership when responsibility changes. | The coordinator mutates the index. The writer receives a sealed job by value. |
| Distinguish units | Wrap values whose accidental interchange is dangerous. Validate at construction. | A byte quota, timestamp and duration can all be integers. Adding two timestamps should be impossible. |
| Express alternatives | Use an enum with relevant data in each variant. Match exhaustively inside the core. | A save can be pending, sealed, writing or finished. A finished result carries its receipt or failure. |
| Vary behavior | Begin with a concrete function. Use a small trait when there is a real substitution point. | Deterministic tests can replace a publication backend. A timestamp can just be passed in. |

## Keep control flow readable

- **Use iterators for data transformations.** Walk eligible packets lazily. Collect only when the owner actually needs a collection, with a checked limit. Prefer an explicit loop for quota reclamation, cancellation or several early exits.
- **Use pattern matching for decisions.** Keep uncommon failures near the boundary. Use a short early return for an irrelevant stale generation. Avoid wildcard arms that would silently accept new lifecycle states.
- **Expose behavior selectively.** Keep fields private, use crate-level visibility for shared internals and expose only what binary consumers need. Give modules and functions snake_case names, types UpperCamelCase and constants SCREAMING_SNAKE_CASE.

## The abstraction test

Compose a coordinator from small operations with clear owners. Keep one tested implementation of critical actions such as quota accounting and file publication. Two similar five-line routines may stay separate when their failure rules differ. Introduce a generic only when the type parameter represents meaningful variation and the public bounds remain understandable.

---

References · [S27](sources.md#s27) · [S31](sources.md#s31) · [S50](sources.md#s50)
