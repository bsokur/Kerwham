# Follow each allocation

The replay payload may outlive its entry in the index. Put its memory charge on the allocation owner. A save can retain that owner while new gameplay displaces old entries.

## Choose ownership deliberately

| Form | Use when | Avoid this mistake |
| --- | --- | --- |
| Borrow or move | A reader finishes before the owner returns, or one worker takes responsibility. | Extending a native borrow to cover queued work. Use an owned lease or an explicit bounded copy. |
| Box | One owner needs heap storage, a fixed-size slice or indirection for a large value. | Boxing a small descriptor on every frame without measuring the allocation cost. |
| Rc | Multiple owners stay on one thread, such as local editor view state. | Sending it across a thread boundary. Break reference cycles with weak back-references. |
| Arc | The index and a save worker share immutable, thread-safe packet storage. | Assuming Arc makes the inner value thread-safe. Keep mutations with the coordinator. |
| Cow | An input normally stays borrowed but sometimes needs an owned normalized value. | Triggering a hidden large copy on mutation. Keep it away from frame payloads. |

## What cloning costs

Cloning a vector of bytes duplicates its contents. Cloning an Arc handle retains the allocation and increments a reference count. Prefer explicit Arc cloning when sharing is intended. Check conversion costs too, since moving bytes into a different allocation type can copy them.

For F8 and F9, share an immutable owner containing the bytes and quota permit. Release each writer reference after its last use. Check that removing the live entry cannot return its permit while the writer still reads it. Put bounds on the snapshot's reference list as well.

## Profile before optimizing

Measure an optimized build over warm-up, steady recording, save and shutdown. Log allocation count per second, copied bytes per frame, peak live capacity, queue depth and the lifetime of pinned bytes. Compare an uninstrumented run separately.

Use static dispatch for known implementations in frequently executed loops. A trait object is reasonable for runtime selection outside those loops. Compare CPU time and binary size before replacing a clear interface with a generic one. Stop when the measured bottleneck is gone.

---

References · [S27](sources.md#s27) · [S28](sources.md#s28) · [S29](sources.md#s29) · [S30](sources.md#s30) · [S31](sources.md#s31) · [S48](sources.md#s48) · [S51](sources.md#s51)
