use super::*;

#[derive(Default)]
struct Mock {
    stats: Stats,
    refuses: bool,
    clears: usize,
    submissions: usize,
}
unsafe extern "system" fn submit(ctx: *mut c_void, data: *const Submission) -> i32 {
    // SAFETY: tests keep a dedicated mock alive for the whole session.
    let host = unsafe { &mut *ctx.cast::<Mock>() };
    let Some(prop) = (unsafe { data.as_ref() }) else {
        host.clears += 1;
        if !host.refuses {
            host.stats = Stats::default();
        }
        return OK;
    };
    host.submissions += 1;
    if prop.serial != host.stats.serial {
        host.stats = Stats {
            serial: prop.serial,
            status: 1,
            ..Stats::default()
        };
    }
    OK
}
unsafe extern "system" fn read(ctx: *mut c_void, out: *mut Stats) -> i32 {
    // SAFETY: the caller owns the output and the mock lives through drop.
    unsafe {
        *out = (*ctx.cast::<Mock>()).stats;
    }
    OK
}
static SERVICE: Service = Service {
    size: size_of::<Service>() as u32,
    version: 1,
    submit,
    read,
};
fn scene(host: *mut Mock) -> Scene {
    Scene::new(Some(Renderer {
        table: &SERVICE,
        context: host as usize,
    }))
}
fn frame() -> Frame {
    Frame {
        actor: 0,
        position: Vec3::new(10., 20., 2.),
        velocity: Vec3::ZERO,
        heading: 0.,
        interior: false,
        wanted: 0,
        mission: false,
        clock_paused: false,
        time: [0; 3],
        vehicle: None,
    }
}

#[test]
fn original_mesh_is_opaque_bounded_and_removable() {
    let mut catalog = Catalog::new([]);
    let token = crate_mesh::mount(&mut catalog).unwrap();
    let m = catalog.model(ASSET).unwrap();
    assert_eq!((m.texture.width, m.texture.height), (256, 256));
    assert!(
        m.texture
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[3] == 255)
    );
    assert!(m.prop.indices.len() <= 768 && m.prop.vertices.len() <= 1024);
    assert!(
        m.prop
            .vertices
            .iter()
            .all(|v| v.position.iter().all(|f| f.abs() < 5.)
                && v.uv.iter().all(|u| (0.0..=1.0).contains(u)))
    );
    assert_eq!(size_of::<Vertex>(), 20);
    assert_eq!(size_of::<Stats>(), 24);
    assert_eq!(size_of::<Submission>(), 72);
    assert!(catalog.unmount(&token));
    assert!(catalog.model(ASSET).is_err());
}

#[test]
fn serial_placement_depth_and_cleanup_are_independent() {
    let mut mock = Mock::default();
    let mut s = scene(&raw mut mock);
    let mut f = frame();
    assert_eq!(s.spawn(f), "Crate submitted");
    assert_eq!(s.stage(), "submitted");
    assert_eq!(s.spawn(f), "World prop service busy");
    assert_eq!(mock.submissions, 1);
    let fixed = s.evidence()["position"].clone();
    assert_eq!(fixed["y"], 23.5);
    assert!((fixed["z"].as_f64().unwrap() - 1.05).abs() < 0.001);
    f.position.y += 2.;
    mock.stats.status = 2;
    mock.stats.draws = 3;
    s.tick(Some(f), false);
    assert_ne!(s.inspect(), "Crate inspected");
    mock.stats.depth = 2;
    s.tick(Some(f), false);
    assert_eq!(s.stage(), "drawn");
    assert_eq!(s.inspect(), "Crate inspected");
    assert_eq!(s.evidence()["position"], fixed);
    assert_eq!(s.remove(), "Crate removed");
    assert_eq!(s.stage(), "removed");
    assert_eq!(s.evidence()["draws"], 0);
    assert_eq!(mock.clears, 1);
    assert_eq!(s.spawn(f), "Crate submitted");
    assert_eq!(s.serial, 2);
    assert_eq!(s.inspections, 0);
    drop(s);
    assert_eq!(mock.clears, 2);
}

#[test]
fn context_loss_expiry_and_uncertain_removal() {
    let mut mock = Mock::default();
    let mut s = scene(&raw mut mock);
    for case in 0..6 {
        let mut f = frame();
        assert_eq!(s.spawn(f), "Crate submitted");
        match case {
            0 => f.actor = 1,
            1 => f.interior = true,
            2 => s.active.as_mut().unwrap().since -= TTL,
            3 => f.position.y += 60.,
            4 => f.mission = true,
            _ => {}
        }
        assert!(s.tick(Some(f), case == 5));
        assert_eq!(s.stage(), "removed");
    }
    assert_eq!(s.spawn(frame()), "Crate submitted");
    mock.refuses = true;
    assert_eq!(s.remove(), "Crate cleanup unconfirmed");
    assert_eq!(mock.stats.serial, s.serial);
    assert_eq!(s.stage(), "failed");
    assert_eq!(s.spawn(frame()), "World prop service busy");
    mock.refuses = false;
    assert_eq!(s.remove(), "Crate removed");
    assert_eq!(mock.stats.serial, 0);
    assert!(!mock.refuses);
}

#[test]
fn no_fallback_on_missing_renderer_unsafe_frame_or_foreign_serial() {
    let mut mock = Mock::default();
    let mut s = scene(&raw mut mock);
    let f = frame();
    assert_eq!(Scene::new(None).spawn(f), "World prop renderer unavailable");
    let invalid = Frame {
        heading: f32::NAN,
        ..f
    };
    assert_ne!(s.spawn(invalid), "Crate submitted");
    assert_eq!(mock.submissions, 0);
    assert_eq!(s.spawn(f), "Crate submitted");
    mock.stats.serial = 4;
    s.tick(Some(f), false);
    assert_eq!(s.stage(), "failed");
    drop(s);
    assert_eq!(mock.clears, 0);
}

#[test]
fn pair_uses_one_atlas_and_independent_oriented_volumes() {
    let mut mock = Mock::default();
    let mut s = scene(&raw mut mock);
    let mut f = frame();
    assert_eq!(s.spawn_pair(f), "Crates submitted");
    let p = s.active.as_ref().unwrap();
    let mesh = p.mesh.as_ref().unwrap();
    assert_eq!(mesh.vertices.len(), 768);
    assert_eq!(mesh.indices.len(), 1152);
    assert!(mesh.indices[576..].iter().all(|&i| i >= 384));
    assert_eq!(s.evidence()["count"], 2);
    assert_eq!(s.evidence()["ground"], "estimated");
    let points: [Vec3; 2] = [0, 1].map(|i| p.layout.objects[i].point([0., 0., 0.8]));
    assert!((points[1].distance(points[0]) - 2.08).abs() < 0.001);
    mock.stats.draws = 1;
    mock.stats.depth = 2;
    mock.stats.status = 2;
    for (id, position) in points.into_iter().enumerate() {
        f.position = position;
        s.tick(Some(f), false);
        assert_eq!(s.evidence()["nearest"], id);
        assert_eq!(s.evidence()["overlap"], true);
        f.position.z += 0.23;
        s.tick(Some(f), false);
        assert_eq!(s.evidence()["overlap"], true);
        f.position.z += 1.;
        s.tick(Some(f), false);
        assert_eq!(s.evidence()["overlap"], false);
    }
    assert_eq!(s.inspect(), "Crate inspected");
    assert_eq!(s.remove(), "Crate removed");
    assert_eq!(s.evidence()["count"], 0);
    assert_eq!(mock.clears, 1);
}
