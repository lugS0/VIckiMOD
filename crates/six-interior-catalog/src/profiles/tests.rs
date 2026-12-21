use super::*;
use geometry::LIMBO;

fn summary(key: &str, title: &str) -> Value {
    json!({
        "archetypes": [{
            "name": 10, "key_name": key,
            "rooms": [[LIMBO, [-6,-6,-2],[6,6,4], null], [11, [-5,-5,0],[0,0,3], 1],
                       [12, [0,0,0],[5,5,3], 2], {"name": 13}, {"name": 14}]
        }],
        "placements": [{"archetype": 10}],
        "location_lookup": {"10": title},
    })
}

#[test]
fn classifies_complete_tokens_and_preserves_unknowns() -> Result<()> {
    for (key, title, expected) in [
        (
            "NM09_GYM_1_GFA",
            "LOCATION_DYNAMIX_FITNESS_NAME",
            "native_business",
        ),
        ("INT_CLT_1", "LOCATION_DRIPDROPS_NAME", "illegal_shop_front"),
        ("DN20_BNK_1_GF", "", "high_security_bank"),
        (
            "SS_WHS_1",
            "LOCATION_KOLT_STASH_HOUSE_NAME",
            "gang_compound",
        ),
        (
            "SS_HSE_1",
            "LOCATION_DYNAMIX_FITNESS_NAME",
            "native_business",
        ),
        ("INT_DEL_26", "", "unknown_unlisted"),
        (
            "INT_GRG_3",
            "LOCATION_RESIDENTIAL_HOUSE_NAME",
            "unknown_unlisted",
        ),
        ("HARBOR_FOREST", "Corked Winebank", "unknown_unlisted"),
        ("", "Donovanbanks Jewelry", "public_commercial"),
        ("INT_PWN_1", "Empeños", "native_business"),
        ("garage", "Code", "keypad_garage"),
    ] {
        let catalog = build(&summary(key, title))?;
        let entry = &catalog["interiors"][0];
        assert_eq!(entry["category"], expected, "{key} {title}");
        assert_eq!(entry["rooms"][0]["restricted"], false);
        if matches!(
            expected,
            "keypad_garage" | "native_business" | "unknown_unlisted"
        ) {
            for field in ["loot_spawns", "prop_anchors", "npc_schedules"] {
                assert_eq!(entry[field], json!([]));
            }
            assert_eq!(entry["has_commercial_alarm"], false);
        }
        if key == "INT_PWN_1" {
            assert_eq!(entry["is_fence_or_pawn"], true);
        }
    }
    assert_eq!(humanize("BK04_SKY_1_GFA_BESPOKE"), "Bk04 Sky 1");
    Ok(())
}

#[test]
fn titles_follow_tenant_positions_and_refresh_keeps_ids() -> Result<()> {
    let mut src = summary("SHARED", "Gym");
    src["placements"] = [100, 0, 200, 400]
        .iter()
        .map(|x| json!({"archetype": 10, "position": [x,0,0]}))
        .collect();
    src["entry_points_by_hash"] = json!({"10":[[1,0,0],[101,0,0],[201,0,0],[201,0,0]]});
    src["titles_by_hash"] = json!({"10":["Gym", "Bank", "Previous", ""]});
    let mut catalog = build(&src)?;
    let rows = &catalog["interiors"];
    assert_eq!(rows[0]["display_name"], "Bank");
    assert_eq!(rows[0]["entry_pos"]["x"], 101.0);
    assert_eq!(rows[0]["rooms"][1]["restricted"], true);
    assert_eq!(rows[0]["loot_spawns"][0]["kind"], "safe");
    assert_eq!(
        rows[0]["loot_spawns"][0]["pos"],
        json!({"x":97.5,"y":-2.5,"z":0.85})
    );
    assert_eq!(rows[0]["npc_schedules"][2]["role"], "armed_guard");
    assert_eq!(rows[1]["display_name"], "Gym");
    assert_eq!(rows[2]["display_name"], "Leonida Interior #3");
    assert_eq!(rows[3]["entry_pos"]["x"], 400.0);
    let review = review(&catalog)?;
    assert_eq!(review[0]["placement_id"], 3);
    assert_eq!(review[1]["placement_id"], 4);
    src["titles_by_hash"]["10"][1] = "Invalid".into();
    src["key_names"] = json!({"10":"INT_DEL_1"});
    refresh(&mut catalog, &src)?;
    assert_eq!(catalog["interiors"][0]["placement_id"], 1);
    assert_eq!(catalog["interiors"][0]["category"], "unknown_unlisted");
    assert_eq!(catalog["interiors"][0]["loot_spawns"], json!([]));
    Ok(())
}

#[test]
fn skip_empty_shells_link_floors_and_prune_puzzle_stops() -> Result<()> {
    let mut src = summary("sky", "Lobby");
    src["archetypes"].as_array_mut().unwrap().extend([
        json!({"name":20, "rooms":[]}),
        json!({"name":30, "key_name":"keypad", "rooms":[{"name":99}]}),
    ]);
    src["placements"] = json!([
        {"archetype":20}, {"archetype":10}, {"archetype":30, "position":[0,0,5]},
        {"archetype":10, "position":[22,0,20]}, {"archetype":10, "position":[1,0,-3.5]},
    ]);
    let mut catalog = build(&src)?;
    let rows = &catalog["interiors"];
    assert_eq!(rows.as_array().unwrap().len(), 4);
    assert_eq!(rows[0]["elevator_priority"], "synthetic_fallback");
    assert_eq!(rows[0]["elevator_stops"][0]["target_placement_id"], 4);
    assert_eq!(rows[0]["elevator_stops"][0]["floor_label"], "Lower (z=-4m)");
    assert_eq!(rows[0]["elevator_stops"][1]["target_placement_id"], 3);
    assert_eq!(rows[1]["elevator_stops"], json!([]));
    assert_eq!(rows[0]["prop_anchors"][3]["kind"], "sit");
    assert_eq!(rows[0]["npc_schedules"][0]["role"], "resident");
    catalog["interiors"][0]["elevator_stops"] = json!([{"target_placement_id": 2}]);
    enrich(&mut catalog, false)?;
    assert_eq!(
        catalog["interiors"][0]["elevator_priority"],
        "physical_stairs_or_balcony"
    );
    Ok(())
}

#[test]
fn prop_headings_match_reference_after_widening_f32_rotations() -> Result<()> {
    for (z, w, degrees) in [
        (0.06104854_f32, 0.9981348_f32, 7.00000014832957),
        (0.25881904, 0.9659258, 29.99999946747904),
        (-0.13052619, 0.9914449, 345.00000049213645),
    ] {
        let tr = Transform::from_source(&json!({
            "rotation":[0,0,-f64::from(z),f64::from(w)]
        }))?;
        assert_eq!(tr.heading(), degrees);
    }
    Ok(())
}

#[test]
fn upgrades_sparse_profiles_and_rejects_malformed_roots() -> Result<()> {
    let mut catalog = json!({"interiors": [
        {"placement_id":1, "category":"public_commercial", "open_hour":0, "close_hour":0},
        {"placement_id":2, "category":"private_residence", "transform":{"pos":{"x":15},"rot":{"w":1}},
         "prop_anchors":[{"kind":"sit"}], "npc_schedules":[{"role":"resident"}]}
    ]});
    enrich(&mut catalog, false)?;
    let rows = &catalog["interiors"];
    assert_eq!(rows[0]["loot_spawns"], json!([]));
    assert_eq!(rows[0]["prop_anchors"], json!([]));
    assert_eq!(rows[0]["npc_schedules"][0]["spawn_pos"]["z"], 0.5);
    assert_eq!(rows[1]["loot_spawns"][0]["pos"]["x"], 15.0);
    assert_eq!(rows[1]["prop_anchors"], json!([{"kind":"sit"}]));
    assert_eq!(rows[1]["npc_schedules"], json!([{"role":"resident"}]));
    assert!(enrich(&mut json!([]), false).is_err());
    assert!(refresh(&mut json!({"interiors":[3]}), &json!({})).is_err());
    assert!(build(&json!(null)).is_err());
    Ok(())
}

#[test]
fn rotation_correction_is_instance_specific_and_idempotent() -> Result<()> {
    let mut src = summary("NM05B_MOD_1_BESPOKE", "");
    src["archetypes"][0]["name"] = 165546424.into();
    src["archetypes"][0]["rooms"] = json!([[42, [-9, -24, 0], [10, -4, 7], 0]]);
    src["location_lookup"] = json!({"165546424":"LOCATION_VICEVINYL_NAME"});
    src["placements"] = json!([
        {"archetype":165546424, "position":[0,0,0], "rotation":[0,0,0.503773,0.863836]},
        {"archetype":165546424, "position":[-392.558,1683.548,2.180], "rotation":[0,0,0.503773,0.863836]}
    ]);
    let mut catalog = build(&src)?;
    assert_eq!(catalog["interiors"][0]["transform"]["rot"]["z"], 0.503773);
    assert_eq!(catalog["interiors"][1]["transform"]["rot"]["z"], -0.503773);
    assert!(
        catalog["interiors"][1]["world_aabb"]["max"]["x"]
            .as_f64()
            .unwrap()
            > -367.0
    );
    let before = catalog.clone();
    enrich(&mut catalog, false)?;
    assert_eq!(catalog, before);
    Ok(())
}
