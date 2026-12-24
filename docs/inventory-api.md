# Inventory and equipped containers

The SDK groups DiscoveryV1 rows by equipment position. This read service
can be available in a normal player build. Resolve it after connecting
to Core. Keep reads independent of the optional write services.

For quantity changes, use a [validation Core](sdk-readiness.md#build-and-runtime-gates)
and a [disposable Playground profile](playground.md#managed-validation).
The player getters for `vickimod_core_loot_bags_v3` and `vickimod_core_loot_direct_v2`
return null. The `bag_trials` capability requires both tables. Check the
actual slot and route before submitting a change.

## Read both carry positions

```rust
use vickimod_sdk::loot::discovery;

#[cfg(windows)]
fn show_equipment() -> Option<()> {
    let tree = (discovery::resolve()?.read)();
    if tree.inventory == 0 { return None; }
    for (slot, carrier) in tree.carriers() {
        println!("{slot:?} holds {:08X}", carrier.equipment.item);
        let Some(contents) = carrier.contents else {
            println!("Incomplete contents");
            continue;
        };
        for row in contents {
            let name = discovery::names().map(|lookup| lookup(row.item));
            let text = name.as_ref().and_then(|item| item.name()).unwrap_or("Unknown");
            println!("{} x {} [{:08X}]", row.count, text, row.item);
        }
    }
    Some(())
}
```

Use `tree.carrier(Slot::A)` or `tree.carrier(Slot::B)` for one position.
The same bag type or item name can appear in both. Children must link
to the same parent item, equipment position and depth. A missing position
or an ambiguous parent yields no carrier. Check `tree.partial` before
assuming a missing row means an absent item. For a visible carrier,
`contents: None` means the observed rows disagree with the child count,
while an empty list means the game reported zero children. Unknown
equipment is discoverable even when its ability to hold loot is unclear.

## Select an existing stack

```rust
use vickimod_sdk::loot::{WEED, inventory::{Slot, Change}};
use vickimod_sdk::loot_spawn::trial;

// Only preview a requested quantity. This queues no award.
fn preview(actor: u32, delta: i64) -> Option<(Change, u64)> {
    let bags = trial::bags()?;
    let sample = (bags.inspect)();
    let plan = sample.select(Slot::B, WEED, delta)?;
    if plan.actor != actor { return None; }
    let sequence = (bags.arm)(plan.item, plan.actor, plan.delta, plan.slot);
    (sequence != 0).then_some((plan, sequence))
}
```

For a supported item, `sample.quantity(slot, item)` returns an observed
count including zero. Missing containers and unsupported items return
`None`. Selection accepts signed amounts of 1, 2, 5 or 10 units on an
existing stack and requires at least one unit to remain. A full bag may
still fail the native allocation check. The SDK does not infer capacity.

On later ticks, wait for `ARMED` and require
`plan.matches_preview(&sample, sequence)`. Cancel the preview if it no
longer matches. Only confirm a reviewed request via the manual Loot Lab
or approved automation. Core repeats its allocation check with private
owner and stack identities. Require `CONFIRMED` with a matching transaction,
report and exact inventory change. Treat `UNCERTAIN` as potentially spent
and stop. The shared budget permits one submission per direction per
process. A pair of operations cannot guarantee an atomic transfer.

## Compatibility and validation

Core checks the title's equipment parent, A or B position, one container
unit, stable links and identities, and direct children in the loot
contents slot. With existing contents, a new container type needs no
hardcoded bag ID or physical object handle. An unfamiliar empty container
remains observation-only until the title supplies evidence of loot.
The two previously verified bag types retain their empty-container
behavior. The item presets, title route checks and payment restrictions
remain unchanged. Physical pickup models and seller estimates use
separate evidence and are outside this API.

For an in-game check, equip a new type with an existing supported stack
and inspect both slots. Run the MCP `inventory_pair` suite once. Verify
that its selected stack increments then returns to its original count,
the other position remains unchanged and both receipts match. The suite
chooses the first eligible item and position. For a specific position
use the explicit target in Loot Lab on a fresh validation session.
