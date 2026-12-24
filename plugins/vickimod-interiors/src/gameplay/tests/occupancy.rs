use super::*;

fn generated_engine() -> InteriorsEngine {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalog");
    let file = std::env::var_os("VICKIMOD_TEST_CATALOG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| dir.join("generated/interiors_catalog.json"));
    let (_, overrides) = InteriorsEngine::check_watch_mtime(&file, Some(&dir.join("overrides")));
    InteriorsEngine::new(InteriorsEngine::load_merged_catalog(&file, &overrides).unwrap())
}

fn walk(
    ctrl: &mut GameplayController,
    engine: &InteriorsEngine,
    pos: Vec3,
    collision: bool,
    ticks: usize,
) -> usize {
    walk_with_witnesses(ctrl, engine, pos, collision, ticks, &[])
}

fn walk_with_witnesses(
    ctrl: &mut GameplayController,
    engine: &InteriorsEngine,
    pos: Vec3,
    collision: bool,
    ticks: usize,
    witnesses: &[Witness],
) -> usize {
    let ctx = WorldQueryCtx {
        witnesses,
        inside_interior_collision: collision,
        ..WorldQueryCtx::unclaimed()
    };
    (0..ticks)
        .map(|_| {
            let (_, effects) = ctrl.tick_with_ctx(
                engine,
                &FramePlan::default(),
                pos,
                Vec3::new(6.0, 0.0, 0.0),
                false,
                2,
                1_000_000,
                0.25,
                0,
                &UiInputSnapshot::default(),
                &ctx,
            );
            effects
                .iter()
                .filter(|e| matches!(e, GameplayEffect::SetWantedLevel(_)))
                .count()
        })
        .sum()
}

#[test]
#[ignore = "requires the locally generated game catalog"]
fn generated_catalog_sidewalks_and_dynamix_fitness() {
    let engine = generated_engine();
    assert_eq!(
        engine.profile(2363).unwrap().category,
        VenueCategory::KeypadGarage
    );
    assert!(engine.profile(2363).unwrap().preserve_native_keypad);
    assert_eq!(
        engine.profile(90).unwrap().elevator_priority,
        ElevatorPriority::NativeMovingCab
    );
    let mut ctrl = GameplayController::default();
    for p in &engine.catalog().interiors {
        ctrl.save_records
            .entry(p.placement_id)
            .or_default()
            .forced_doors_mask = 1;
        assert_eq!(
            walk(&mut ctrl, &engine, p.effective_entry_pos(), false, 48),
            0
        );
        assert_eq!(ctrl.active_interior, None);
        assert_eq!(ctrl.stealth.state, StealthState::Clear);
    }
    let gym = engine
        .catalog()
        .interiors
        .iter()
        .find(|p| p.display_name == "LOCATION_DYNAMIX_FITNESS_NAME")
        .unwrap();
    assert!(gym.native_business());
    assert!(gym.loot_spawns.is_empty() && gym.npc_schedules.is_empty());
    ctrl.save_records
        .entry(gym.placement_id)
        .or_default()
        .security_heat_tier = 1;
    let center = interior_step_in_pos(gym);
    assert_eq!(walk(&mut ctrl, &engine, center, true, 80), 0);
    assert_eq!(ctrl.active_interior, Some(gym.placement_id));
    assert_eq!(ctrl.legal_open_visit_pid, Some(gym.placement_id));
    assert_eq!(ctrl.stealth.state, StealthState::Clear);
}

#[test]
#[ignore = "requires the locally generated game catalog"]
fn generated_catalog_vice_vinyl_security() {
    const PLACEMENT: u32 = 565;
    let engine = generated_engine();
    let mut ctrl = GameplayController::default();
    ctrl.save_records
        .entry(PLACEMENT)
        .or_default()
        .forced_doors_mask = 1;
    let shop = engine.profile(PLACEMENT).unwrap();
    use vickimod_sdk::native_map::{AreaStyle, MapArea};
    assert_eq!(shop.archetype_hash, 165546424);
    let area = MapArea::for_interior(1, shop, AreaStyle::BuildingBlue).unwrap();
    let shell = MapArea::for_interior_padded(
        1,
        shop,
        AreaStyle::BuildingBlue,
        vickimod_sdk::native_map::AreaPadding {
            walls: 1.0,
            below: 4.0,
            above: 8.0,
        },
    )
    .unwrap();
    assert_eq!(shell.id(), area.id());
    assert!((shell.bottom() + 1.8333).abs() < 0.01);
    assert!((shell.bottom() + shell.height() - 17.8504).abs() < 0.01);
    assert!(
        shell
            .points()
            .iter()
            .all(|[x, y]| (-418.0..-364.0).contains(x) && (1659.0..1705.0).contains(y))
    );
    for [x, y] in area.points() {
        let points = shell.points();
        for (i, [ax, ay]) in points.iter().enumerate() {
            let [bx, by] = points[(i + 1) % points.len()];
            let dist = ((bx - ax) * (y - ay) - (by - ay) * (x - ax)) / (bx - ax).hypot(by - ay);
            assert!(dist >= 0.99);
        }
    }
    // Extrema of the verified room hull, independent of map rendering.
    for [x, y] in [
        [-396.8618, 1672.5372],
        [-366.5728, 1680.5436],
        [-404.8255, 1702.6826],
        [-415.4395, 1683.9225],
    ] {
        assert!(
            area.points()
                .iter()
                .any(|[a, b]| (a - x).hypot(b - y) < 0.002)
        );
    }
    for venue in engine
        .catalog()
        .interiors
        .iter()
        .filter(|p| p.native_business())
    {
        assert!(venue.loot_spawns.is_empty() && venue.npc_schedules.is_empty());
        assert!(venue.prop_anchors.is_empty() && !venue.has_commercial_alarm);
        assert_eq!(crate::engine::active_schedule_count(venue, 12, None), 0);
    }
    assert!(shop.native_business());
    assert!(shop.loot_spawns.is_empty() && shop.prop_anchors.is_empty());
    assert!(shop.npc_schedules.is_empty() && !shop.has_commercial_alarm);
    assert!(BrowserFilter::Commercial.matches(shop, false));
    for pos in [
        Vec3::new(-403.24, 1700.99, 3.08), // first sidewalk pass
        Vec3::new(-393.34, 1695.73, 3.18), // second sidewalk pass
        Vec3::new(-380.05, 1693.41, 5.81), // outdoor climb
        Vec3::new(-381.56, 1690.26, 7.29), // top landing
    ] {
        let witness = Witness {
            placement_id: PLACEMENT,
            pos,
            ..JANITOR
        };
        assert_eq!(
            walk_with_witnesses(&mut ctrl, &engine, pos, false, 64, &[witness]),
            0
        );
        assert_eq!(ctrl.active_interior, None);
        // Even an erroneous collision sample cannot trigger a VIckiMOD alarm.
        assert_eq!(
            walk_with_witnesses(&mut ctrl, &engine, pos, true, 64, &[witness]),
            0
        );
        assert_eq!(ctrl.stealth.state, StealthState::Clear);
    }
    for pos in [
        Vec3::new(-400.34, 1691.78, 3.21), // back of shop
        Vec3::new(-384.08, 1686.77, 6.61), // upstairs through the door
        Vec3::new(-385.90, 1687.75, 6.61), // internal staircase
    ] {
        assert_eq!(walk(&mut ctrl, &engine, pos, true, 64), 0);
        assert_eq!(ctrl.active_interior, Some(PLACEMENT));
        assert_eq!(ctrl.active_policy, Some(DoorPolicy::OpenSilent));
    }
    let rooms = business_rooms(shop);
    assert_eq!(rooms.iter().map(|r| r.0).collect::<Vec<_>>(), [1, 2, 3, 4]);
    let origin = Vec3::new(-400.34, 1691.78, 3.21);
    ctrl.inspector.open = true;
    ctrl.inspector.selected_row = ROOM_ROW;
    let inspect = |ctrl: &mut GameplayController, pos, mission, right| {
        ctrl.tick_with_ctx(
            &engine,
            &FramePlan::default(),
            pos,
            Vec3::ZERO,
            mission,
            2,
            1_000_000,
            0.1,
            0,
            &UiInputSnapshot {
                nav_right: right,
                nav_confirm: !right,
                ..Default::default()
            },
            &indoors(),
        )
    };
    let (hud, _) = inspect(&mut ctrl, origin, false, true);
    assert!(hud.inspector_lines[ROOM_ROW].0.contains("Room 2"));
    let (_, effects) = inspect(&mut ctrl, origin, true, false);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, GameplayEffect::TeleportPlayer(_)))
    );
    let (_, effects) = inspect(&mut ctrl, origin, false, false);
    assert!(effects.contains(&GameplayEffect::TeleportPlayer(rooms[1].1)));
    let (_, effects) = inspect(&mut ctrl, rooms[1].1, false, false);
    assert!(effects.contains(&GameplayEffect::TeleportPlayer(origin)));
    assert!(!ctrl.inspector.rooms.visiting());
}

#[test]
fn native_business_keeps_room_access_without_mod_stock_or_heat() {
    let mut cat = test_catalog();
    let p = &mut cat.interiors[0];
    p.category = VenueCategory::NativeBusiness;
    p.has_commercial_alarm = true;
    let engine = InteriorsEngine::new(cat);
    let shop = engine.profile(1).unwrap();
    let record = InteriorSaveRecord {
        security_heat_tier: 3,
        ..Default::default()
    };
    assert_eq!(
        crate::engine::active_schedule_count(shop, 12, Some(&record)),
        0
    );
    assert!(active_loot_spawns(shop, Some(&record)).is_empty());
    assert!(!shop.has_commercial_alarm);
    assert!(!business_rooms(shop).is_empty());
    assert!(business_rooms(engine.profile(2).unwrap()).is_empty());
}

#[test]
fn vanilla_entrance_and_dev_map_respect_their_controls() {
    let mut cat = test_catalog();
    cat.interiors[0].category = VenueCategory::NativeBusiness;
    let engine = InteriorsEngine::new(cat);
    let mut ctrl = GameplayController::default();
    let origin = engine.profile(1).unwrap().effective_entry_pos();
    let tick = |ctrl: &mut GameplayController, pos, input: UiInputSnapshot| {
        ctrl.tick_with_ctx(
            &engine,
            &FramePlan::default(),
            pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.1,
            0,
            &input,
            &WorldQueryCtx::unclaimed(),
        )
    };
    let (hud, effects) = tick(
        &mut ctrl,
        origin,
        UiInputSnapshot {
            press_e: true,
            ..Default::default()
        },
    );
    assert!(hud.native_prompt.is_none());
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, GameplayEffect::SetPlayerPose(..)))
    );
    ctrl.inspector.open = true;
    ctrl.inspector.selected_row = ROOM_ROW;
    let confirm = || UiInputSnapshot {
        nav_confirm: true,
        ..Default::default()
    };
    let (hud, effects) = tick(&mut ctrl, origin, confirm());
    assert_eq!(hud.inspector_lines.len(), ROOM_ROW + 1);
    let dest = effects
        .iter()
        .find_map(|e| match e {
            GameplayEffect::TeleportPlayer(pos) => Some(*pos),
            _ => None,
        })
        .unwrap();
    let (_, effects) = tick(&mut ctrl, dest, confirm());
    assert!(effects.contains(&GameplayEffect::TeleportPlayer(origin)));
    ctrl.map_debug = true;
    let (hud, _) = tick(
        &mut ctrl,
        origin,
        UiInputSnapshot {
            nav_down: true,
            nav_confirm: true,
            ..Default::default()
        },
    );
    assert!(hud.inspector_lines[MAP_ROW].0.contains("On"));
}

#[test]
fn map_uses_category_rotation_scale_and_current_floor() {
    let mut cat = test_catalog();
    let p = &mut cat.interiors[0];
    p.category = VenueCategory::HighSecurityBank;
    p.transform.rot.z = -std::f32::consts::FRAC_1_SQRT_2;
    p.transform.rot.w = std::f32::consts::FRAC_1_SQRT_2;
    p.transform.scale_xy = 0.5;
    let mut upstairs = p.rooms[0].clone();
    upstairs.local_aabb.min.z = 4.0;
    p.rooms.push(upstairs);
    let mut limbo = p.rooms[0].clone();
    limbo.name_hash = crate::engine::LIMBO_JOAAT;
    p.rooms.push(limbo);
    cat.interiors[1].category = VenueCategory::IllegalShopFront;
    let engine = InteriorsEngine::new(cat);
    let pos = Vec3::new(100.0, 100.0, 5.0);
    let outside = crate::venue_map::project(&engine, pos, None);
    assert_eq!(outside.len(), 2);
    assert_eq!(outside[0].rgb, [112, 224, 143]);
    let inside = crate::venue_map::project(&engine, pos, Some(1));
    assert_eq!(inside.len(), 1);
    assert_eq!(inside[0].points[0], [9, 11]);
    let front = crate::venue_map::project(&engine, Vec3::new(300.0, 100.0, 5.0), Some(2));
    assert_eq!(front[0].rgb, [255, 210, 72]);
}

#[test]
fn sidewalks_floors_and_rotated_corners_never_count_as_entry() {
    let mut cat = test_catalog();
    let p = &mut cat.interiors[0];
    p.has_balcony_or_roof_entry = true;
    p.transform.rot.z = -std::f32::consts::FRAC_1_SQRT_2;
    p.transform.rot.w = std::f32::consts::FRAC_1_SQRT_2;
    p.transform.scale_xy = 0.5;
    p.transform.scale_z = 0.5;
    let mut limbo = p.rooms[0].clone();
    limbo.name_hash = crate::engine::LIMBO_JOAAT;
    limbo.local_aabb.max.y = 25.0;
    p.rooms.push(limbo);
    let engine = InteriorsEngine::new(cat);
    let mut ctrl = GameplayController::default();
    ctrl.save_records.entry(1).or_default().forced_doors_mask = 1;
    for (pos, collision) in [
        (Vec3::new(100.0, 100.0, 5.0), false), // sidewalk even inside the room box
        (Vec3::new(97.8, 100.0, 5.0), true),   // limbo only
        (Vec3::new(98.1, 100.0, 5.0), true),   // wall inset
        (Vec3::new(100.0, 100.0, 9.0), true),  // floor above
    ] {
        assert_eq!(
            walk_with_witnesses(&mut ctrl, &engine, pos, collision, 64, &[JANITOR]),
            0
        );
        assert_eq!(ctrl.active_interior, None);
        assert_eq!(ctrl.stealth.state, StealthState::Clear);
    }
    assert!(!ctrl.save_records[&1].discovered);
    assert_eq!(
        walk_with_witnesses(
            &mut ctrl,
            &engine,
            Vec3::new(100.0, 102.5, 5.0),
            true,
            100,
            &[JANITOR],
        ),
        1
    );
}

#[test]
fn scheduled_or_unseeing_npcs_cannot_report_trespass() {
    let mut cat = test_catalog();
    let mut guard = cat.interiors[0].npc_schedules[0].clone();
    guard.role = NpcRole::ArmedGuard;
    cat.interiors[0].npc_schedules.push(guard);
    let engine = InteriorsEngine::new(cat);
    let mut ctrl = GameplayController::default();
    assert_eq!(walk(&mut ctrl, &engine, JANITOR.pos, true, 100), 0);
    assert_eq!(ctrl.active_interior, Some(1));
    assert_eq!(ctrl.stealth.state, StealthState::Clear);
    let unseen = [
        Witness {
            sees_player: false,
            ..JANITOR
        },
        Witness {
            sees_player: false,
            role: NpcRole::ArmedGuard,
            ..JANITOR
        },
        Witness {
            placement_id: 2,
            ..JANITOR
        },
        Witness {
            pos: Vec3::new(100.0, 105.0, 5.0),
            ..JANITOR
        },
        Witness {
            npc_id: 0,
            ..JANITOR
        },
    ];
    assert_eq!(
        walk_with_witnesses(&mut ctrl, &engine, JANITOR.pos, true, 100, &unseen),
        0
    );
    assert_eq!(ctrl.stealth.state, StealthState::Clear);
}

#[test]
fn sight_loss_cancels_passive_call_inside_before_dispatch() {
    let engine = InteriorsEngine::new(test_catalog());
    let mut ctrl = GameplayController::default();
    assert_eq!(
        walk_with_witnesses(&mut ctrl, &engine, JANITOR.pos, true, 44, &[JANITOR]),
        0
    );
    assert!(matches!(
        ctrl.stealth.state,
        StealthState::Interruptible911Call { caller_id: 77, .. }
    ));
    assert_eq!(walk(&mut ctrl, &engine, JANITOR.pos, true, 100), 0);
    assert_eq!(ctrl.active_interior, Some(1));
    assert_eq!(ctrl.stealth.state, StealthState::Clear);
}

#[test]
fn unwitnessed_breach_and_loot_only_dispatch_with_an_alarm() {
    for alarm in [false, true] {
        let mut cat = test_catalog();
        cat.interiors[0].elevator_stops.clear();
        cat.interiors[0].has_commercial_alarm = alarm;
        let engine = InteriorsEngine::new(cat);
        let mut ctrl = GameplayController::default();
        for input in [
            UiInputSnapshot {
                press_g: true,
                ..Default::default()
            },
            UiInputSnapshot {
                press_e: true,
                ..Default::default()
            },
        ] {
            ctrl.tick_with_ctx(
                &engine,
                &FramePlan::default(),
                JANITOR.pos,
                Vec3::ZERO,
                false,
                2,
                1_000_000,
                0.1,
                0,
                &input,
                &indoors(),
            );
        }
        assert_eq!(ctrl.carry_bag_value, 3_500);
        assert_eq!(
            walk(&mut ctrl, &engine, JANITOR.pos, true, 100),
            usize::from(alarm)
        );
    }
}

#[test]
fn exiting_or_switching_buildings_cancels_passive_call_before_final_tick() {
    let mut cat = test_catalog();
    cat.interiors[0].entry_pos = Some(Vec3::new(107.0, 100.0, 5.0));
    cat.interiors[1].entry_pos = Some(Vec3::new(100.0, 100.0, 5.0));
    let engine = InteriorsEngine::new(cat);
    for (exit, collision) in [
        (Vec3::new(100.0, 100.0, 5.0), false),
        (Vec3::new(300.0, 100.0, 5.0), true),
        (Vec3::ZERO, false),
    ] {
        let mut ctrl = GameplayController::default();
        assert_eq!(
            walk_with_witnesses(&mut ctrl, &engine, JANITOR.pos, true, 44, &[JANITOR]),
            0
        );
        assert_eq!(ctrl.active_interior, Some(1));
        assert!(matches!(
            ctrl.stealth.state,
            StealthState::Interruptible911Call { .. }
        ));
        assert_eq!(
            walk_with_witnesses(&mut ctrl, &engine, exit, collision, 60, &[JANITOR]),
            0
        );
        assert_eq!(ctrl.stealth.state, StealthState::Clear);
    }
}

#[test]
fn uncertain_rooms_and_native_doors_ignore_old_forced_locks() {
    for category in [VenueCategory::KeypadGarage, VenueCategory::UnknownUnlisted] {
        let mut cat = test_catalog();
        cat.interiors[0].category = category;
        let engine = InteriorsEngine::new(cat);
        let mut ctrl = GameplayController::default();
        ctrl.save_records.entry(1).or_default().forced_doors_mask = 1;
        let pos = Vec3::new(100.0, 100.0, 5.0);
        assert_eq!(walk(&mut ctrl, &engine, pos, true, 60), 0);
        for ctx in [indoors(), WorldQueryCtx::unclaimed()] {
            let (hud, effects) = ctrl.tick_with_ctx(
                &engine,
                &FramePlan::default(),
                pos,
                Vec3::ZERO,
                false,
                2,
                0,
                0.1,
                0,
                &UiInputSnapshot {
                    press_e: true,
                    press_g: true,
                    ..Default::default()
                },
                &ctx,
            );
            assert!(hud.native_prompt.is_none() && hud.door_indicators.is_empty());
            assert!(effects.is_empty());
        }
    }
    let mut cat = test_catalog();
    cat.interiors[1].transform = cat.interiors[0].transform;
    cat.interiors[1].world_aabb = cat.interiors[0].world_aabb;
    let engine = InteriorsEngine::new(cat);
    let mut ctrl = GameplayController::default();
    assert_eq!(
        walk(&mut ctrl, &engine, Vec3::new(100.0, 100.0, 5.0), true, 80),
        0
    );
    assert_eq!(ctrl.active_interior, None);
}

#[test]
fn highlight_config_validates_ids_and_reconciles_changes() {
    use vickimod_sdk::native_map::AreaStatus;
    let engine = InteriorsEngine::new(test_catalog());
    let mut watch = crate::map_areas::Watcher::default();
    let mut messages = Vec::new();
    let mut changes = Vec::new();
    let valid = r#"[{"placement_id":1,"archetype_hash":43690,"style":"jewelry"}]"#;
    let updated = valid.replace("jewelry", "building_blue");
    let padded = r#"[{"placement_id":1,"archetype_hash":43690,"style":"building_blue","padding":{"walls":1,"above":8,"below":4}}]"#;
    for data in [
        r#"[{"placement_id":1,"archetype_hash":0,"style":"compound"}]"#,
        valid,
        valid,
        &valid.replace("jewelry", "bad"),
        "[",
        &updated,
        padded,
        "[]",
        "[]",
    ] {
        watch.reconcile(
            data.as_bytes(),
            &engine,
            |s| messages.push(s.to_owned()),
            |old, new| {
                changes.push((old, new));
                AreaStatus::Queued
            },
        );
    }
    assert!(messages.iter().any(|m| m.contains("archetype changed")));
    assert!(messages.iter().any(|m| m.contains("unknown variant")));
    assert_eq!(changes.len(), 4);
    assert!(changes[0].0.is_none());
    assert_eq!(changes[0].1, changes[1].0);
    assert_ne!(changes[1].0, changes[1].1);
    let blue = changes[1].1.unwrap();
    assert_eq!(blue.style_hash(), 0x15EA_34C9);
    assert_eq!(blue.points(), changes[0].1.unwrap().points());
    assert_eq!(changes[1].1, changes[2].0);
    let shell = changes[2].1.unwrap();
    assert_ne!(shell.points(), blue.points());
    assert!((shell.height() - blue.height() - 12.).abs() < 0.001);
    assert_eq!(changes[2].1, changes[3].0);
    assert!(changes[3].1.is_none());
}
