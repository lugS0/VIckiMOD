# Named prop sites

Use [VIckiMOD SDK components](../crates/vickimod-sdk/src/entities/components.rs) to
describe a group of registered props and attach access, payment and loot
rules to their persistent names. The plugin chooses which models it trusts,
where the group belongs and how players interact with it. The JSON cannot
run code or request a payment by itself.

The [Workshop example](../examples/vickimod-workshop/) builds a standalone
plugin from a one-site scene. You can test planning and settlement
offline. Live props, charges and bag claims require a
[validation Core](sdk-readiness.md#build-and-runtime-gates).

## Define a scene

[Playground's world.json](../plugins/vickimod-playground/world.json) contains
three examples. Playground embeds this fixture at build time. Mods can
pass their own JSON bytes to `compile` when loading a world. The MCP
interface accepts only the three pinned names.

Stand at the anchor and face the center case. Use Loot once to inspect
and again at 3.4 to 5.3 m to spawn a bag with three Weed and two Marked
Bills. Each claim lasts across stream-out and saves, even if nobody picks
up the bag. The left case admits actor 0. Step right until the pass case
is nearest to review a $1 checking purchase. A separate physical Loot
press confirms it. Moving out of reach or switching targets cancels
review. Only a matched receipt grants that actor ownership. Clearing
the validation scene explicitly discards its saved claims and ownership
on the next game save and does not refund any purchases.

An example scene with an explicit permission list follows.

```json
{
  "version": 1,
  "placements": [
    {
      "name": "workshop.tools",
      "model": "workshop_case",
      "label": "Inspect tools",
      "offset": [1, 3, 0],
      "heading": 45,
      "radius": 4,
      "access": "grant",
      "grants": [0, 1]
    }
  ]
}
```

Call `components::compile(bytes, anchor, heading, resolve)` with an
explicit UTF-8 JSON byte slice. Bound the read to 16 KiB plus one byte
to detect overflow. The resolver takes a model name and returns
`Option<u64>` from your [registered catalog](native-archetypes.md).
Returning `None` rejects the scene. Keep the resolver free of side effects.
Compilation validates the entire scene before returning any placements.

| Field | Version 1 rules |
|---|---|
| `placements` | 1–32 rows, unique names and keys, no unknown fields |
| `name` | Up to 63 bytes, dot-separated lowercase ASCII identifiers. Each starts with a letter and may include digits and underscores |
| `model` | A single such identifier, up to 63 bytes |
| `offset` | Right, forward and up in metres relative to the anchor and its heading. Each component is within ±10,000 m |
| `heading` | Degrees relative to the anchor, −360 through 360 |
| `radius` | Interaction distance in metres, greater than 0 and at most 8 |
| `respawn_ms` | Optional prop cooldown, 0 through 86,400,000 ms. Omitting it makes prop consumption permanent |
| `label` | 1–48 bytes of plain ASCII letters, digits, spaces or simple punctuation. No markup, leading or trailing spaces |
| `loot` | Optional nonempty array of unique numeric `item` IDs and positive integer `count` values. Use [supported item IDs](../crates/vickimod-sdk/src/loot_spawn/trial.rs) and at most 12 total units |

The SDK derives each key from its name. Treat names as stable across
versions. Use one plugin namespace per scene with [WorldStream](entities.md)
and pass the compiled placements into `WorldStream::new`. Poll against
current game observations and choose one nearby verified site for input.
The SDK checks key, model, serial, position, interaction radius and frozen
state for purchases and loot. Access alone only describes policy.

## Check access

Create one `site.initial()` state per new site. Use
`site.access(&state, actor)` for the current player. Actor 0 is Lucia
and actor 1 is Jason. Unknown actors always receive `Denied`.

| `access` | Additional fields | Result |
|---|---|---|
| `"anyone"` | None | Both actors admitted |
| `"actor"` | `"actor": 0` or `1` | One fixed actor |
| `"owner"` | `"owner": 0` or `1` | Preassigned owner |
| `"owner"` | `"payment": {"method":"checking","amount":1}` | Offers a purchase until a matched settlement assigns the buyer |
| `"grant"` | `"grants": []` or unique actor IDs in that array | Call `site.set_grant(&mut state, actor, allow)` to change this site's permissions |

Only the grant policy permits manual changes. A paid site assigns one
owner even when the checking account is shared. Treat `Locked` and
`Consumed` as unavailable.

## Review a purchase

1. Offer a quote only on `Access::Purchase` and explicit player input.
   Use `site.price()`. Amounts are 1–1,000,000 whole dollars. Core can
   enforce smaller limits. Use `cash` or `checking` with no automatic
   fallback. Build a `buckme::Request` with a fresh nonzero key unique
   across the merchant's entire session, the current actor, negative price,
   your registered merchant label, the exact site label as memo and a
   supported icon. Never share order keys across sites or retries.
2. Call `site.prepare(&mut state, entity, player, actor, &mut checkout, request)`
   under the plugin's save lock. This reserves the site and prepares a
   quote. It performs no debit. Keep the returned `Purchase` in memory.
3. Recheck the same live serial, actor and range before requesting
   confirmation with `checkout.submit(purchase.id())`. Cancel an abandoned
   preview with `checkout.cancel`. Poll submitted orders on the same
   [Checkout](../crates/vickimod-sdk/src/payments.rs). Never automate approval.
4. Call `site.settle(&mut state, purchase, &mut checkout)` under the save
   lock. A matching single-use settlement grants ownership. A confirmed
   cancellation or rejection unlocks the offer. A balance change, an old
   receipt or a missing response grants nothing. Keep uncertain orders locked.

## Deliver a bag once

On an allowed interaction, call `site.reserve(&mut state, entity, player, actor)`
under the save lock. Keep the returned `Loot` in memory. Recheck the
entity serial against `loot.serial()` and submit `loot.manifest()` once
through the native physical pickup service. Use `site.finish(&mut state,
loot, true)` after it accepts the submission. Pass false only if you know
the request was never submitted. Leave an ambiguous reservation locked.
The site spends its drop on submission. Confirm the physical bag and its
contents independently. A prop respawn never replenishes this one-shot bag.

## Save and restore

Save the original anchor and heading, verified placements and site states
through the synchronized game save callback. Never persist native handles,
order IDs or reservation tokens. On a confirmed load, invalidate the old
checkout, discard pending runtime tokens and rebuild the stream. Recompile
using the original anchor and heading and check `site.valid(&state)`
for every row. Float poses sampled from live props can differ from the
authored anchor. Restore only a matching scene. A configuration or model
change needs explicit migration. Silently starting over could duplicate
loot or charge an owner twice.

State fingerprints detect configuration mismatches. The plugin and save
provider remain trusted. Unresolved operations restore locked. This API
does not reconcile an interrupted external transaction across process exits.
