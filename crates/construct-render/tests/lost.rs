//! By itself, as it ends the device and no other test may have one of its own beside it.

use construct_render::{Camera, Finish, Mesh, Scene, Settings, gpu};

/// A graphics card that is gone gives an error each time, and never takes the program down.
#[test]
fn a_lost_graphics_card_is_an_error_and_no_panic() {
    let Ok((dev, q, _)) = gpu::headless_device() else { return eprintln!("no GPU adapter: not tested") };
    let meshes = vec![Mesh { positions: vec![[0.0; 3], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]], indices: vec![0, 1, 2], color: [0.7; 3], finish: Finish::default(), cover: None, layers: vec![], place: glam::Affine3A::IDENTITY }];
    let (sc, cam) = (Scene::new(&meshes), Camera::fit(&meshes, -60.0, 30.0));
    let s = Settings { width: 32, height: 32, samples: 4, ..Default::default() };
    let mut t = gpu::GpuTracer::new(&dev, &q, &sc, 32, 32).unwrap();
    t.restart(&cam, &s).unwrap();
    t.step(1).unwrap();
    dev.destroy();
    // it is told at the latest when the samples are waited for
    let told = t.step(1).and_then(|()| t.wait()).and_then(|()| t.read().map(drop));
    assert!(told.is_err());
    for _ in 0..2 {
        assert!(gpu::render_gpu(&dev, &q, &sc, &cam, &s).is_err());
        assert!(gpu::GpuTracer::new(&dev, &q, &sc, 32, 32).is_err());
    }
}
