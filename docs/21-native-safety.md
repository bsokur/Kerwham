# Contain unsafe Windows calls

Keep the portable core free of unsafe Rust. Put Windows calls behind small adapters that expose safe operations with checked inputs. The person reviewing a call should be able to verify its safety from the surrounding code.

## Proof required at each boundary

| Question | Required answer |
| --- | --- |
| What memory is valid? | Check length, byte arithmetic, alignment, initialization, aliasing and the validity interval. Never construct a slice from a null pointer, even for an empty or silent native buffer. |
| Who owns the resource? | Identify borrowed, transferred or reference-counted ownership. State the exact release operation, thread and expiry event. Pair every successful acquisition with cleanup on all exits. |
| Can it cross threads? | Respect COM apartment affinity and explicit marshaling. Rely on derived thread-safety where possible. Any manual Send or Sync implementation needs a documented proof and adversarial test. |
| Can a callback outlive its owner? | Hold a safe registration token and a live admission guard. Upgrade a weak session reference only after checking its generation. Keep callback state valid while deliveries remain possible. |
| What if the call fails? | Map the native status to a typed error. Complete outstanding API pairs even for stale deliveries. Never let an unwind escape a Windows callback. |

## Recorder-specific lifetime checks

- **Audio.** Release each acquired nonempty WASAPI packet once on its owning thread. Handle the silence flag without reading invalid sample memory. Queue only owned audio.
- **Video.** A capture frame lends a surface briefly. Retain an owned GPU texture until every encoder and static-frame reference releases it. Successful submission alone cannot return a slot to the pool.
- **Shutdown.** Close admission and revoke subscriptions. Wait for admitted callbacks off the callback thread. Retire native objects before shutting down Media Foundation. Test a callback deliberately delayed past source reset.

## Documentation and panic containment

Explain each unsafe operation with an adjacent SAFETY comment stating why the checks hold. Document caller obligations in a Rustdoc Safety section for every unsafe API. Define the callback's safe failure return. An unwind guard cannot handle aborting panics. Keep callbacks small and make ordinary failures explicit.

> A lint checks for the presence of a comment. A human reviewer must verify the ownership and lifetime argument.

---

References · [S02](sources.md#s02) · [S08](sources.md#s08) · [S23](sources.md#s23) · [S34](sources.md#s34) · [S35](sources.md#s35) · [S52](sources.md#s52)
