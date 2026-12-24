# BuckMe merchant validation

The **Payments** tab queues a local request for **VIckiMOD Delivery** (credit)
or **VIckiMOD Garage** (debit). Press Enter to request a preview, switch to
**BuckMe**, review the amount and press Enter again to confirm. This
changes the validation profile's checking balance. Skip payment tests to
inspect existing phone labels without moving money. The session receipts
on Payments retain the last verified checking balance change for each
direction. They describe VIckiMOD requests only. Confirm the phone label separately.

For each direction the plugin registers a namespaced transaction type
with Core on the first request. It verifies the returned label, name and
icon against the registry before queuing anything. The registration
identifies a VIckiMOD receipt within a session. It does not authenticate a mod.

## Comparing the phone with a receipt

Open the in-game checking history for several seconds. If possible,
display an Unknown entry beside a named entry. Inspect
`diagnostics.merchants` in the current Playground snapshot.

| Field | Evidence |
| --- | --- |
| `types` | Local definitions, VIckiMOD icon IDs and the labels Core assigned. A null label means the type has no verified registration yet. |
| `matched_receipt` | The most recent matched transaction and report for that direction, including the observed amount and actor. An unresolved request remains in the top-level payment record. |
| `stock_trace.labels` | English stock text lookups accumulated across this session. Hits count lookups, including repeats and uses outside the phone. |
| `stock_trace.available`, `ready`, `catching_up`, `incomplete` | Whether the runtime log opened, the trace started, there is a possible backlog or the worker detected lost evidence. |
| `phone_binding` | Reserved for a verified link between an individual statement row and a merchant. Currently null. |

The worker follows only the current validation runtime log with
`VICKIMOD_MERCHANT_TRACE=1`. It keeps at most 32 distinct allowlisted name/key
pairs. The trace does not publish raw log text. It requires the host's
English text trace, and other languages may have no matches.

The same Unknown key can appear for ordinary vehicle registration and
for mod transactions. Never assign a merchant from a matching amount,
a recent shop, or a nearby lookup in time. A native binding needs a
verified per-entry merchant selector and an icon reference, followed by
a phone check that unrelated rows still have their own names and icons.
The plugin leaves all stock text and icons intact.
