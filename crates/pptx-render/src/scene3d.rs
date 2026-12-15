//! Shape projection and shading for DrawingML scene3d and sp3d.
//! Camera presets and light rigs use the MS-OI29500 tables from the TS renderer.
//! Coordinates are left-handed: right, down, toward the viewer.
use crate::angles::Circle;
use crate::wire::{Host, answer, arg};
use jscompat::{
    math_atan2 as atan2, math_hypot as hypot, math_pow as pow, math_round, number_to_string,
};
use libm::{cos, sin};
use serde::Deserialize;
use serde_json::{Value, json};
use std::f64::consts::PI;
type V = [f64; 3];
type Mat = [V; 3];
type Point = [f64; 2];
type Ring = Vec<Point>;
const D: f64 = 1. / 60000.;
const PX_PER_MM100: f64 = 96. / 2540.;
const FRONT: V = [0., 0., 1.];
const BACK: V = [0., 0., -1.];

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Rotation {
    lat: f64,
    lon: f64,
    rev: f64,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Bevel {
    preset: String,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Scene {
    camera_preset: String,
    camera_rot: Option<Rotation>,
    light_rig: Option<String>,
    light_dir: String,
    light_rot: Option<Rotation>,
    extrusion_emu: f64,
    z_emu: f64,
    extrusion_color: Option<String>,
    material: String,
    bevel_top: Option<Bevel>,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Shape {
    rings: Vec<Vec<f64>>,
    w: f64,
    h: f64,
    depth_px: f64,
    z_px: f64,
    bevel_px: f64,
    scene: Scene,
    front_color: String,
    side_color: String,
    stroke_color: Option<String>,
    stroke_width_px: Option<f64>,
    front_uses_fill: bool,
}
struct Camera {
    parallel: bool,
    rotation: V,
    origin: Point,
    skew: f64,
    skew_angle: f64,
    eye: V,
}
fn camera(scene: &Scene) -> Option<Camera> {
    let (parallel, [rx, ry, rz, ox, oy, skew, skew_angle, vx, vy, vz]) = match scene
        .camera_preset
        .as_str()
    {
        "isometricBottomDown" => (
            true,
            [
                2124000.0, 18882000.0, 17988000.0, 0., 0., 0., 0., 0., 0., 0.,
            ],
        ),
        "isometricBottomUp" => (
            true,
            [2124000.0, 2718000.0, 3612000.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricLeftDown" => (
            true,
            [2100000.0, 2700000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricLeftUp" => (
            true,
            [19500000.0, 2700000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricOffAxis1Left" => (
            true,
            [1080000.0, 3840000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricOffAxis1Right" => (
            true,
            [1080000.0, 20040000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricOffAxis1Top" => (
            true,
            [
                18078000.0, 18390000.0, 3456000.0, 0., 0., 0., 0., 0., 0., 0.,
            ],
        ),
        "isometricOffAxis2Left" => (
            true,
            [1080000.0, 1560000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricOffAxis2Right" => (
            true,
            [1080000.0, 17760000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricOffAxis2Top" => (
            true,
            [
                18078000.0, 3210000.0, 18144000.0, 0., 0., 0., 0., 0., 0., 0.,
            ],
        ),
        "isometricOffAxis3Bottom" => (
            true,
            [
                3522000.0, 18390000.0, 18144000.0, 0., 0., 0., 0., 0., 0., 0.,
            ],
        ),
        "isometricOffAxis3Left" => (
            true,
            [20520000.0, 3840000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricOffAxis3Right" => (
            true,
            [20520000.0, 20040000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricOffAxis4Bottom" => (
            true,
            [3522000.0, 3210000.0, 3456000.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricOffAxis4Left" => (
            true,
            [20520000.0, 1560000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricOffAxis4Right" => (
            true,
            [20520000.0, 17760000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricRightDown" => (
            true,
            [19500000.0, 18900000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricRightUp" => (
            true,
            [2100000.0, 18900000.0, 0.0, 0., 0., 0., 0., 0., 0., 0.],
        ),
        "isometricTopDown" => (
            true,
            [
                19476000.0, 2718000.0, 17988000.0, 0., 0., 0., 0., 0., 0., 0.,
            ],
        ),
        "isometricTopUp" => (
            true,
            [
                19476000.0, 18882000.0, 3612000.0, 0., 0., 0., 0., 0., 0., 0.,
            ],
        ),
        "legacyObliqueBottom" => (true, [0.0, 0.0, 0.0, 0.0, 0.5, 50.0, 90.0, 0., 0., 0.]),
        "legacyObliqueBottomLeft" => (true, [0.0, 0.0, 0.0, -0.5, 0.5, 50.0, 45.0, 0., 0., 0.]),
        "legacyObliqueBottomRight" => (true, [0.0, 0.0, 0.0, 0.5, 0.5, 50.0, 135.0, 0., 0., 0.]),
        "legacyObliqueFront" => (true, [0.0, 0.0, 0.0, 0., 0., 0., 0., 0., 0., 0.]),
        "legacyObliqueLeft" => (true, [0.0, 0.0, 0.0, -0.5, 0.0, 50.0, -360.0, 0., 0., 0.]),
        "legacyObliqueRight" => (true, [0.0, 0.0, 0.0, 0.5, 0.0, 50.0, 180.0, 0., 0., 0.]),
        "legacyObliqueTop" => (true, [0.0, 0.0, 0.0, 0.0, -0.5, 50.0, -90.0, 0., 0., 0.]),
        "legacyObliqueTopLeft" => (true, [0.0, 0.0, 0.0, -0.5, -0.5, 50.0, -45.0, 0., 0., 0.]),
        "legacyObliqueTopRight" => (true, [0.0, 0.0, 0.0, 0.5, -0.5, 50.0, -135.0, 0., 0., 0.]),
        "legacyPerspectiveBottom" => (
            false,
            [0.0, 0.0, 0.0, 0.0, 0.5, 50.0, 90.0, 0.0, 3472.0, 25000.0],
        ),
        "legacyPerspectiveBottomLeft" => (
            false,
            [
                0.0, 0.0, 0.0, -0.5, 0.5, 50.0, 45.0, -3472.0, 3472.0, 25000.0,
            ],
        ),
        "legacyPerspectiveBottomRight" => (
            false,
            [
                0.0, 0.0, 0.0, 0.5, 0.5, 50.0, 135.0, 3472.0, 3472.0, 25000.0,
            ],
        ),
        "legacyPerspectiveFront" => (
            false,
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 25000.0],
        ),
        "legacyPerspectiveLeft" => (
            false,
            [
                0.0, 0.0, 0.0, -0.5, 0.0, 50.0, -360.0, -3472.0, 0.0, 25000.0,
            ],
        ),
        "legacyPerspectiveRight" => (
            false,
            [0.0, 0.0, 0.0, 0.5, 0.0, 50.0, 180.0, 3472.0, 0.0, 25000.0],
        ),
        "legacyPerspectiveTop" => (
            false,
            [0.0, 0.0, 0.0, 0.0, -0.5, 50.0, -90.0, 0.0, -3472.0, 25000.0],
        ),
        "legacyPerspectiveTopLeft" => (
            false,
            [
                0.0, 0.0, 0.0, -0.5, -0.5, 50.0, -45.0, -3472.0, -3472.0, 25000.0,
            ],
        ),
        "legacyPerspectiveTopRight" => (
            false,
            [
                0.0, 0.0, 0.0, 0.5, -0.5, 50.0, -135.0, 3472.0, -3472.0, 25000.0,
            ],
        ),
        "obliqueBottom" => (true, [0.0, 0.0, 0.0, 0.0, 0.5, 30.0, 90.0, 0., 0., 0.]),
        "obliqueBottomLeft" => (true, [0.0, 0.0, 0.0, -0.5, 0.5, 30.0, 45.0, 0., 0., 0.]),
        "obliqueBottomRight" => (true, [0.0, 0.0, 0.0, 0.5, 0.5, 30.0, 135.0, 0., 0., 0.]),
        "obliqueLeft" => (true, [0.0, 0.0, 0.0, -0.5, 0.0, 30.0, -360.0, 0., 0., 0.]),
        "obliqueRight" => (true, [0.0, 0.0, 0.0, 0.5, 0.0, 30.0, 180.0, 0., 0., 0.]),
        "obliqueTop" => (true, [0.0, 0.0, 0.0, 0.0, -0.5, 30.0, -90.0, 0., 0., 0.]),
        "obliqueTopLeft" => (true, [0.0, 0.0, 0.0, -0.5, -0.5, 30.0, -45.0, 0., 0., 0.]),
        "obliqueTopRight" => (true, [0.0, 0.0, 0.0, 0.5, -0.5, 30.0, -135.0, 0., 0., 0.]),
        "orthographicFront" => (true, [0.0, 0.0, 0.0, 0., 0., 0., 0., 0., 0., 0.]),
        "perspectiveAbove" => (
            false,
            [20400000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0],
        ),
        "perspectiveAboveLeftFacing" => (
            false,
            [
                2358000.0, 858000.0, 20466000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0,
            ],
        ),
        "perspectiveAboveRightFacing" => (
            false,
            [
                2358000.0, 20742000.0, 1134000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0,
            ],
        ),
        "perspectiveBelow" => (
            false,
            [1200000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0],
        ),
        "perspectiveContrastingLeftFacing" => (
            false,
            [
                624000.0, 2634000.0, 21384000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0,
            ],
        ),
        "perspectiveContrastingRightFacing" => (
            false,
            [
                624000.0, 18966000.0, 216000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0,
            ],
        ),
        "perspectiveFront" => (
            false,
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0],
        ),
        "perspectiveHeroicExtremeLeftFacing" => (
            false,
            [
                486000.0, 2070000.0, 21426000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 18981.0,
            ],
        ),
        "perspectiveHeroicExtremeRightFacing" => (
            false,
            [
                486000.0, 19530000.0, 174000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 18981.0,
            ],
        ),
        "perspectiveHeroicLeftFacing" => (
            false,
            [
                20940000.0, 858000.0, 156000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0,
            ],
        ),
        "perspectiveHeroicRightFacing" => (
            false,
            [
                20940000.0, 20742000.0, 21444000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0,
            ],
        ),
        "perspectiveLeft" => (
            false,
            [0.0, 1200000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0],
        ),
        "perspectiveRelaxed" => (
            false,
            [18576000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0],
        ),
        "perspectiveRelaxedModerately" => (
            false,
            [19488000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0],
        ),
        "perspectiveRight" => (
            false,
            [0.0, 20400000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 38451.0],
        ),

        _ => return None,
    };
    let rotation = scene
        .camera_rot
        .as_ref()
        .map_or([rx, ry, rz], |r| [r.lat, r.lon, r.rev])
        .map(|n| n * D);
    Some(Camera {
        parallel,
        rotation,
        origin: [ox, oy],
        skew: skew / 100.,
        skew_angle: rad(skew_angle),
        eye: [vx, vy, vz].map(|n| n * PX_PER_MM100),
    })
}
fn flat_camera(scene: &Scene, mirror: bool) -> Option<Value> {
    let cam = camera(scene)?;
    if scene.extrusion_emu > 0. || scene.z_emu != 0. {
        return None;
    }
    let [lat, lon, rev] = cam.rotation;
    let norm = |a: f64| ((a % 360.) + 360.) % 360.;
    let near = |a| !(0.5..=359.5).contains(&norm(a));
    let rotation = if rev == 0. { 0. } else { -rev };
    if !mirror {
        return (near(lat) && near(lon)).then(|| json!(rotation));
    }
    if !cam.parallel || cam.skew != 0. {
        return None;
    }
    let flip_v = (norm(lat) - 180.).abs() < 0.5;
    let flip_h = (norm(lon) - 180.).abs() < 0.5;
    if (!flip_v && !near(lat)) || (!flip_h && !near(lon)) || (!flip_h && !flip_v && rev == 0.) {
        return None;
    }
    Some(json!({"flipH":flip_h,"flipV":flip_v,"rotationDeg":rotation}))
}
struct Light(V, V, bool);
struct Rig {
    ambient: f64,
    lights: &'static [Light],
    transform: Mat,
}
fn rig(scene: &Scene, bevel: bool) -> Rig {
    let (ambient, lights): (f64, &[Light]) = match scene.light_rig.as_deref().unwrap_or("threePt") {
        "balanced" => (
            0.13,
            &[
                Light([1.05, 1.05, 1.05], [0.5263, -0.4092, -0.7453], true),
                Light([1.0, 1.0, 1.0], [-0.9386, 0.3426, -0.041], true),
                Light([0.5, 0.5, 0.5], [0.0934, 0.763, 0.6396], true),
            ],
        ),
        "brightRoom" => (
            1.5,
            &[
                Light([1.0, 1.0, 1.0], [0.0, -1.0, 0.0], true),
                Light([1.0, 1.0, 1.0], [0.8227, -0.1882, -0.5364], false),
                Light([-0.5, -0.5, -0.5], [0.0, 0.0, -1.0], true),
                Light([0.5, 0.5, 0.5], [0.0, 1.0, 0.0], true),
            ],
        ),
        "chilly" => (
            0.11,
            &[
                Light([0.31, 0.32, 0.32], [0.6574, -0.7316, -0.1806], true),
                Light([0.45, 0.45, 0.45], [-0.3539, -0.1505, -0.9231], true),
                Light([1.03, 1.02, 1.15], [0.672, -0.6185, -0.4073], true),
                Light([0.41, 0.45, 0.48], [-0.5781, 0.7976, 0.1722], true),
            ],
        ),
        "contrasting" => (
            1.0,
            &[
                Light([1.0, 1.0, 1.0], [0.0, -1.0, 0.0], false),
                Light([1.0, 1.0, 1.0], [0.0, 1.0, 0.0], false),
            ],
        ),
        "flat" => (
            1.0,
            &[
                Light([0.821, 0.821, 0.821], [-0.9546, -0.1619, -0.2502], false),
                Light([2.072, 2.54, 2.91], [0.0009, 0.8605, 0.5095], false),
                Light([3.843, 3.843, 3.843], [0.6574, -0.7316, -0.1806], false),
            ],
        ),
        "flood" => (
            0.13,
            &[
                Light([1.1, 1.1, 1.1], [0.5685, -0.7651, -0.3022], true),
                Light([1.1, 1.1, 1.1], [-0.2366, -0.9595, -0.1531], true),
                Light([0.55, 0.55, 0.55], [-0.8982, 0.1386, -0.4171], true),
            ],
        ),
        "freezing" => (
            0.0,
            &[
                Light([0.53, 0.567, 0.661], [0.6574, -0.7316, -0.1806], true),
                Light([0.37, 0.461, 0.461], [-0.2781, -0.4509, -0.8482], true),
                Light([0.649, 0.638, 0.904], [0.672, -0.6185, -0.4073], true),
                Light([0.971, 1.19, 1.363], [-0.1825, 0.968, 0.1722], true),
            ],
        ),
        "glow" => (
            1.0,
            &[
                Light([1.0, 1.0, 1.0], [0.0, -1.0, 0.0], true),
                Light([0.7, 0.7, 0.7], [0.0, 1.0, 0.0], true),
            ],
        ),
        "harsh" => (
            0.28,
            &[
                Light([0.88, 0.88, 0.88], [0.6689, -0.6755, -0.3104], true),
                Light([0.88, 0.88, 0.88], [-0.592, -0.7371, -0.326], true),
            ],
        ),
        "legacyFlat1" => (
            0.305,
            &[
                Light([0.58, 0.58, 0.58], [0.0, 0.0, -0.2], true),
                Light([0.29, 0.29, 0.29], [0.0, 0.0, -0.2], true),
            ],
        ),
        "legacyFlat2" => (
            0.305,
            &[
                Light([0.58, 0.58, 0.58], [-1.0, -1.0, -0.2], true),
                Light([0.29, 0.29, 0.29], [0.0, 1.0, -0.2], true),
            ],
        ),
        "legacyFlat3" => (
            0.305,
            &[
                Light([0.58, 0.58, 0.58], [0.0, -1.0, -0.2], true),
                Light([0.29, 0.29, 0.29], [0.0, 1.0, -0.2], true),
            ],
        ),
        "legacyFlat4" => (
            0.305,
            &[
                Light([0.58, 0.58, 0.58], [1.0, -1.0, -0.2], true),
                Light([0.29, 0.29, 0.29], [0.0, 1.0, -0.2], true),
            ],
        ),
        "legacyHarsh1" => (
            0.061,
            &[
                Light([0.793, 0.793, 0.793], [0.0, 0.0, -0.2], true),
                Light([0.214, 0.214, 0.214], [0.0, 0.0, -0.2], true),
            ],
        ),
        "legacyHarsh2" => (
            0.061,
            &[
                Light([0.793, 0.793, 0.793], [-1.0, -1.0, -0.2], true),
                Light([0.214, 0.214, 0.214], [0.0, 1.0, -0.2], true),
            ],
        ),
        "legacyHarsh3" => (
            0.061,
            &[
                Light([0.793, 0.793, 0.793], [0.0, -1.0, -0.2], true),
                Light([0.214, 0.214, 0.214], [0.0, 1.0, -0.2], true),
            ],
        ),
        "legacyHarsh4" => (
            0.061,
            &[
                Light([0.793, 0.793, 0.793], [1.0, -1.0, -0.2], true),
                Light([0.214, 0.214, 0.214], [0.0, 1.0, -0.2], true),
            ],
        ),
        "legacyNormal1" => (
            0.153,
            &[
                Light([0.671, 0.671, 0.671], [0.0, 0.0, -0.2], true),
                Light([0.183, 0.183, 0.183], [0.0, 0.0, -0.2], true),
            ],
        ),
        "legacyNormal2" => (
            0.153,
            &[
                Light([0.671, 0.671, 0.671], [-1.0, -1.0, -0.2], true),
                Light([0.183, 0.183, 0.183], [0.0, 1.0, -0.2], true),
            ],
        ),
        "legacyNormal3" => (
            0.153,
            &[
                Light([0.671, 0.671, 0.671], [0.0, -1.0, -0.2], true),
                Light([0.183, 0.183, 0.183], [0.0, 1.0, -0.2], true),
            ],
        ),
        "legacyNormal4" => (
            0.153,
            &[
                Light([0.671, 0.671, 0.671], [1.0, -1.0, -0.2], true),
                Light([0.183, 0.183, 0.183], [0.0, 1.0, -0.2], true),
            ],
        ),
        "morning" => (
            0.0,
            &[
                Light([0.669, 0.648, 0.596], [0.6574, -0.7316, -0.1806], true),
                Light([0.459, 0.454, 0.385], [-0.2781, -0.4509, -0.8482], true),
                Light([0.9, 0.86, 0.83], [0.672, -0.6185, -0.4073], true),
                Light([0.911, 0.846, 0.728], [-0.1825, 0.968, 0.1722], true),
            ],
        ),
        "soft" => (
            0.3,
            &[Light([0.8, 0.8, 0.8], [-0.6897, 0.2484, -0.6802], true)],
        ),
        "sunrise" => (
            0.0,
            &[
                Light([0.667, 0.63, 0.527], [0.6574, -0.7316, -0.1806], true),
                Light([0.459, 0.459, 0.371], [-0.2781, -0.4509, -0.8482], true),
                Light([0.826, 0.712, 0.638], [0.672, -0.6185, -0.4073], true),
                Light([1.511, 1.319, 0.994], [-0.1825, 0.968, 0.1722], true),
            ],
        ),
        "sunset" => (
            0.0,
            &[
                Light([0.672, 0.169, 0.169], [0.6574, -0.7316, -0.1806], true),
                Light([0.459, 0.448, 0.327], [0.0922, -0.3551, -0.9303], true),
                Light([0.775, 0.612, 0.502], [0.672, -0.6185, -0.4073], true),
                Light([0.761, 0.69, 0.397], [-0.424, 0.8891, 0.1722], true),
            ],
        ),
        "twoPt" => (
            0.25,
            &[
                Light([0.84, 0.84, 0.84], [0.5266, -0.4089, -0.7454], true),
                Light([0.3, 0.3, 0.3], [-0.8983, 0.2365, -0.3704], true),
            ],
        ),
        _ => (
            0.0,
            &[
                Light([1.141, 1.141, 1.141], [-0.6515, -0.2693, -0.7093], true),
                Light([0.5, 0.5, 0.5], [0.8482, 0.2469, -0.4686], true),
                Light([1.0, 1.0, 1.0], [0.5634, -0.2812, 0.7769], true),
            ],
        ),
    };
    // Extrusion lights ignore revolution. A flat bevel spins in the inverse direction.
    let transform = if let Some(r) = &scene.light_rot {
        let inverse = transpose(camera_matrix([r.lat * D, r.lon * D, 0.]));
        if bevel && r.rev != 0. {
            mul(rot_z(rad(-r.rev * D)), inverse)
        } else {
            inverse
        }
    } else {
        let dir = ["t", "tr", "r", "br", "b", "bl", "l", "tl"]
            .iter()
            .position(|d| *d == scene.light_dir)
            .unwrap_or_default();
        rot_z(rad(dir as f64 * 45.))
    };
    Rig {
        ambient,
        lights,
        transform,
    }
}
#[derive(Clone, Copy)]
struct Material {
    spec: f64,
    shin: f64,
    diffuse: f64,
    ambient: f64,
    rim: f64,
}
fn material(key: &str) -> Material {
    let [spec, shin, diffuse, ambient, rim] = match key {
        "" | "matte" => [0.0, 1.0, 1.0, 1.0, 0.0],
        "flat" => [0.0, 1.0, 1.0, 1.0, 0.0],
        "legacyMatte" => [0.0, 1.0, 1.0, 1.0, 0.0],
        "plastic" => [0.6, 6.0, 1.0, 1.0, 0.0],
        "legacyPlastic" => [0.8, 4.0, 1.0, 1.0, 0.0],
        "metal" => [0.9, 4.0, 1.05, 1.0, 0.0],
        "legacyMetal" => [0.9, 5.0, 0.55, 0.6, 0.0],
        "softmetal" => [0.6, 4.0, 1.0, 1.0, 0.0],
        "dkEdge" => [0.8, 5.0, 1.0, 1.0, 0.45],
        "softEdge" => [0.4, 4.0, 1.0, 1.0, 0.0],
        "clear" => [0.8, 5.0, 1.0, 1.0, 0.0],
        "powder" => [0.3, 3.0, 1.0, 1.0, 0.0],
        "translucentPowder" => [0.3, 3.0, 1.0, 1.0, 0.0],

        _ => [0.5, 3., 1., 1., 0.],
    };
    Material {
        spec,
        shin,
        diffuse,
        ambient,
        rim,
    }
}
fn powder_tint(rig: &str) -> Option<V> {
    Some(match rig {
        "chilly" => [51.0, 51.0, 59.0],
        "threePt" => [98.0, 98.0, 98.0],
        "flat" => [76.0, 76.0, 76.0],
        "soft" => [72.0, 72.0, 72.0],
        "harsh" => [65.0, 65.0, 65.0],
        "balanced" => [90.0, 90.0, 90.0],
        "brightRoom" => [67.0, 67.0, 67.0],
        "glow" => [54.0, 54.0, 54.0],
        "contrasting" => [54.0, 54.0, 54.0],
        "twoPt" => [83.0, 83.0, 83.0],
        "flood" => [55.0, 55.0, 55.0],
        "freezing" => [16.0, 25.0, 41.0],
        "morning" => [41.0, 37.0, 26.0],
        "sunrise" => [35.0, 29.0, 13.0],
        "sunset" => [37.0, 16.0, 0.0],
        _ => return None,
    })
}
fn face_mul(rig: &str) -> Option<V> {
    Some(match rig {
        "glow" => [0.98, 0.98, 0.98],
        "contrasting" => [0.98, 0.98, 0.98],
        "twoPt" => [0.97, 0.97, 0.97],
        "flood" => [0.85, 0.85, 0.85],
        "freezing" => [0.66, 0.75, 0.86],
        "morning" => [0.86, 0.84, 0.76],
        "sunrise" => [0.84, 0.78, 0.66],
        "sunset" => [0.85, 0.68, 0.53],
        _ => return None,
    })
}
fn bevel_rig_signs(rig: &str) -> Option<Point> {
    Some(match rig {
        "chilly" => [-1.0, 1.0],
        "threePt" => [-1.0, 1.0],
        "flat" => [-1.0, 1.0],
        "soft" => [-1.0, 1.0],
        "harsh" => [-1.0, 1.0],
        "balanced" => [-1.0, 1.0],
        "brightRoom" => [-1.0, 1.0],
        "glow" => [1.0, 1.0],
        "flood" => [1.0, -1.0],
        "freezing" => [1.0, -1.0],
        "morning" => [1.0, -1.0],
        "sunrise" => [1.0, -1.0],
        "sunset" => [1.0, -1.0],
        _ => return None,
    })
}
fn rad(a: f64) -> f64 {
    a * PI / 180.
}
fn dot([x, y, z]: V, [a, b, c]: V) -> f64 {
    x * a + y * b + z * c
}
fn transpose([[a, b, c], [d, e, f], [g, h, i]]: Mat) -> Mat {
    [[a, d, g], [b, e, h], [c, f, i]]
}
fn apply(m: Mat, v: V) -> V {
    m.map(|row| dot(row, v))
}
fn mul(a: Mat, b: Mat) -> Mat {
    let cols = transpose(b);
    a.map(|row| apply(cols, row))
}
fn rot_z(a: f64) -> Mat {
    [[cos(a), sin(a), 0.], [-sin(a), cos(a), 0.], FRONT]
}
fn camera_matrix([lat, lon, rev]: V) -> Mat {
    let (x, y) = (rad(lat), rad(lon));
    let rx = [[1., 0., 0.], [0., cos(x), sin(x)], [0., -sin(x), cos(x)]];
    let ry = [[cos(y), 0., -sin(y)], [0., 1., 0.], [sin(y), 0., cos(y)]];
    mul(rot_z(rad(rev)), mul(rx, ry))
}
fn or_one(n: f64) -> f64 {
    if n == 0. || n.is_nan() { 1. } else { n }
}
impl Rig {
    // Diffuse lighting uses shape space for modern cameras, but highlights
    // always use the view-space normal and a viewer looking along the z axis.
    fn light(&self, normal: V, mat: Material, view: V) -> (V, f64) {
        let mut f = [self.ambient * mat.ambient; 3];
        let mut spec = 0.;
        for &Light(rgb, [x, y, z], diffuse) in self.lights {
            let dir = apply(self.transform, [-y, x, z]);
            let len = or_one(hypot(&dir));
            let toward = dir.map(|v| -v / len);
            let d = dot(normal, toward).max(0.);
            if diffuse {
                for (v, c) in f.iter_mut().zip(rgb) {
                    *v += d * c * mat.diffuse;
                }
            }
            if mat.spec > 0. {
                let [x, y, z] = toward;
                let half = [x, y, z + 1.];
                let nh = (dot(view, half) / or_one(hypot(&half))).max(0.);
                let [r, g, b] = rgb;
                spec += pow(nh, mat.shin) * mat.spec * r.max(g).max(b);
            }
        }
        if mat.rim != 0. {
            let [_, _, z] = view;
            let k = mat.rim + (1. - mat.rim) * z.abs().min(1.);
            f = f.map(|n| n * k);
        }
        (f, spec)
    }
    fn shade(&self, base: V, normal: V, mat: Material, view: V) -> String {
        let (f, spec) = self.light(normal, mat, view);
        hex(zip(base, f, |a, b| a * b + spec * 255.), "")
    }
}
fn zip([a, b, c]: V, [d, e, f]: V, op: impl Fn(f64, f64) -> f64) -> V {
    [op(a, d), op(b, e), op(c, f)]
}
fn rgb(color: &str) -> V {
    let trimmed = color.trim();
    let h = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if matches!(h.len(), 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return [0, 2, 4].map(|i| {
            h.get(i..i + 2)
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                .map_or(0., f64::from)
        });
    }
    if let Some((_, suffix)) = color
        .split_once("rgb(")
        .or_else(|| color.split_once("rgba("))
    {
        let mut iter = suffix
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches(')').parse::<f64>());
        if let (Some(Ok(a)), Some(Ok(b)), Some(Ok(c))) = (iter.next(), iter.next(), iter.next()) {
            return [a, b, c];
        }
    }
    [128.; 3]
}
fn alpha(fill: &str) -> &str {
    if fill.starts_with('#')
        && fill.len() == 9
        && fill.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
    {
        fill.get(7..).unwrap_or_default()
    } else {
        ""
    }
}
fn hex(color: V, alpha: &str) -> String {
    let [r, g, b] = color.map(|v| math_round(v) as u8);
    format!("#{r:02x}{g:02x}{b:02x}{alpha}")
}
fn powder(s: &Scene) -> bool {
    matches!(s.material.as_str(), "powder" | "translucentPowder")
}
fn face_color(fill: &str, scene: &Scene) -> String {
    let rig = scene.light_rig.as_deref().unwrap_or("threePt");
    let base = rgb(fill);
    let color = if powder(scene) {
        powder_tint(rig).map(|t| zip(base, t, |v, k| (v * 0.69 + k).min(227.)))
    } else if scene.material != "flat" {
        face_mul(rig).map(|m| zip(base, m, |a, b| a * b))
    } else {
        None
    };
    color.map_or_else(|| fill.into(), |c| hex(c, alpha(fill)))
}

fn close_ring(points: &mut Ring, rings: &mut Vec<Vec<f64>>) {
    if points.len() < 3 {
        points.clear();
        return;
    }
    let near = |[x, y]: Point, [a, b]: Point| (x - a).abs() < 0.01 && (y - b).abs() < 0.01;
    points.dedup_by(|a, b| near(*a, *b));
    while points.len() > 1
        && points
            .first()
            .zip(points.last())
            .is_some_and(|(&a, &b)| near(a, b))
    {
        points.pop();
    }
    rings.push(points.drain(..).flatten().collect());
}
fn flatten_svg(path: &str, segs: f64) -> Result<Vec<Vec<f64>>, String> {
    if path.len() > 4 * 1024 * 1024 {
        return Err("SVG path too large".into());
    }
    let mut iter = path
        .split(|c| c == ',' || jscompat::is_js_space(c))
        .filter(|s| !s.is_empty());
    let segs = segs.floor().clamp(1., 32.) as usize;
    let mut rings = vec![];
    let mut ring = vec![];
    let mut start = [0., 0.];
    let mut count = 0;
    while let Some(cmd) = iter.next() {
        let mut num = || {
            iter.next()
                .map(jscompat::to_number)
                .filter(|n| n.is_finite())
                .unwrap_or_default()
        };
        match cmd {
            "Z" | "z" => {
                close_ring(&mut ring, &mut rings);
                continue;
            }
            "C" | "Q" => {
                let [x, y] = start;
                let c1 = [num(), num()];
                let c2 = (cmd == "C").then(|| [num(), num()]);
                let end = [num(), num()];
                for step in 1..=segs {
                    let u = step as f64 / segs as f64;
                    let v = 1. - u;
                    let [a, b] = c1;
                    let [ex, ey] = end;
                    let pt = if let Some([c, d]) = c2 {
                        let cubic = |x, a, c, e| {
                            v * v * v * x + 3. * v * v * u * a + 3. * v * u * u * c + u * u * u * e
                        };
                        [cubic(x, a, c, ex), cubic(y, b, d, ey)]
                    } else {
                        let quad = |x, a, e| v * v * x + 2. * v * u * a + u * u * e;
                        [quad(x, a, ex), quad(y, b, ey)]
                    };
                    ring.push(pt);
                }
                start = end;
                count += segs;
            }
            _ => {
                if cmd == "M" {
                    close_ring(&mut ring, &mut rings);
                }
                let x = if matches!(cmd, "M" | "L") {
                    num()
                } else {
                    jscompat::to_number(cmd)
                };
                if !x.is_finite() {
                    continue;
                }
                start = [x, num()];
                ring.push(start);
                count += 1;
            }
        }
        if count > 131072 {
            return Err("too many flattened SVG vertices".into());
        }
    }
    close_ring(&mut ring, &mut rings);
    Ok(rings)
}
fn sample_ring(circle: Circle, w: f64, h: f64, radius: Option<f64>, segs: f64) -> Vec<f64> {
    let mut result = vec![];
    if let Some(r) = radius {
        let r = r.min(w / 2.).min(h / 2.).max(0.);
        if r < 0.5 {
            return vec![0., 0., w, 0., w, h, 0., h];
        }
        if segs < 0. {
            return vec![];
        }
        for (cx, cy, start) in [
            (r, r, PI),
            (w - r, r, -PI / 2.),
            (w - r, h - r, 0.),
            (r, h - r, PI / 2.),
        ] {
            for i in 0..=(segs.floor() as usize).min(8192) {
                let a = start + (i as f64 / segs) * (PI / 2.);
                let [c, s] = circle.point(a);
                result.extend([cx + r * c, cy + r * s]);
            }
        }
    } else {
        for i in 0..(segs.ceil() as usize).min(32768) {
            let a = i as f64 / segs * 2. * PI;
            let [c, s] = circle.point(a);
            result.extend([w / 2. * (1. + c), h / 2. * (1. + s)]);
        }
    }
    result
}
fn edges<T>(ring: &[T]) -> impl Iterator<Item = (&T, &T)> {
    ring.iter().zip(ring.iter().cycle().skip(1))
}
fn triples<T>(ring: &[T]) -> impl Iterator<Item = (&T, &T, &T)> {
    ring.last()
        .into_iter()
        .chain(ring)
        .zip(edges(ring))
        .map(|(a, (b, c))| (a, b, c))
}
fn inside(rings: &[Ring], x: f64, y: f64) -> bool {
    let mut inside = false;
    for ring in rings {
        for (&[xj, yj], &[xi, yi]) in edges(ring) {
            if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                inside = !inside;
            }
        }
    }
    inside
}
fn norm([x, y]: Point) -> Point {
    let len = or_one(hypot(&[x, y]));
    [x / len, y / len]
}
fn outward(rings: &[Ring], [x, y]: Point, [a, b]: Point, [cx, cy]: Point) -> Option<Point> {
    let len = hypot(&[a - x, b - y]);
    if len < 1e-6 {
        return None;
    }
    let nx = (b - y) / len;
    let ny = -(a - x) / len;
    let flip = inside(
        rings,
        (x + a) / 2. + cx + nx * 0.75,
        (y + b) / 2. + cy + ny * 0.75,
    );
    Some(if flip { [-nx, -ny] } else { [nx, ny] })
}
fn inset(ring: &Ring, rings: &[Ring], distance: f64) -> Ring {
    triples(ring)
        .map(|(&[px, py], &[x, y], &[ax, ay])| {
            let [ex, ey] = norm([x - px, y - py]);
            let [fx, fy] = norm([ax - x, ay - y]);
            let sign = if inside(rings, (x + ax) / 2. + fy * 0.75, (y + ay) / 2. - fx * 0.75) {
                -1.
            } else {
                1.
            };
            let [nx, ny] = [ey * sign, -ex * sign];
            let [bx, by] = norm([nx + fy * sign, ny - fx * sign]);
            let half = (bx * nx + by * ny).max(0.35);
            [x - bx * distance / half, y - by * distance / half]
        })
        .collect()
}
fn poly(points: impl IntoIterator<Item = Point>) -> String {
    let mut path = String::new();
    for [x, y] in points {
        path.push_str(if path.is_empty() { "M " } else { " L " });
        path.push_str(&number_to_string(math_round(x * 100.) / 100.));
        path.push(' ');
        path.push_str(&number_to_string(math_round(y * 100.) / 100.));
    }
    path.push_str(" Z");
    path
}
fn profile(preset: &str) -> &'static [(f64, f64)] {
    match preset {
        "relaxedInset" => &[(0.5, -35.), (1., 35.)],
        "angle" | "slope" | "hardEdge" | "coolSlant" | "artDeco" => &[(1., -30.)],
        "convex" | "cross" | "divot" | "riblet" => &[(0.5, 40.), (1., 15.)],
        _ => &[
            (0.12, 62.),
            (0.25, 48.),
            (0.4, 36.),
            (0.55, 25.),
            (0.72, 15.),
            (0.87, 7.),
            (1., 2.),
        ],
    }
}
fn front_face(input: &Shape, path: String, color: String, stroke: bool) -> Value {
    let mut face = json!({"path":path,"color":color});
    if let Some(obj) = face.as_object_mut() {
        if input.front_uses_fill {
            obj.insert("color".into(), json!(input.front_color));
            obj.insert("front".into(), json!(true));
        }
        if stroke && let Some(color) = input.stroke_color.as_deref().filter(|c| !c.is_empty()) {
            obj.insert("stroke".into(), json!(color));
            obj.insert(
                "strokeWidthPx".into(),
                json!(input.stroke_width_px.unwrap_or(1.)),
            );
        }
    }
    face
}
fn bevel(input: &Shape, rings: &[Ring]) -> Option<Value> {
    let scene = &input.scene;
    let (outer, holes) = rings.split_first()?;
    if outer.len() < 3
        || input.bevel_px <= 0.
        || matches!(scene.material.as_str(), "flat" | "legacyMatte")
    {
        return None;
    }
    let [sx, sy] = bevel_rig_signs(scene.light_rig.as_deref().unwrap_or("threePt"))?;
    let width = input.bevel_px.min(input.w / 2.).min(input.h / 2.);
    let lights = rig(scene, true);
    let alpha = alpha(&input.front_color);
    let face = rgb(&face_color(&input.front_color, scene));
    let gain = if powder(scene) { 0.5 } else { 0.7 };
    // Bevel bands use diffuse light relative to the untilted face.
    let matte = material("matte");
    let flat = lights.light(FRONT, matte, FRONT).0;
    let relative = |normal| {
        let lit = lights.light(normal, matte, normal).0;
        let base = zip(face, flat, |a, b| a * b);
        let shaded = zip(face, lit, |a, b| a * b);
        let ratio = zip(base, shaded, |a, b| if a > 0. { b / a } else { 1. });
        hex(zip(face, ratio, |v, r| v * (1. + (r - 1.) * gain)), alpha)
    };
    let mut out = vec![];
    let normals: Vec<_> = edges(outer)
        .map(|(&a, &b)| outward(rings, a, b, [0., 0.]))
        .collect();
    let mut prev = outer.clone();
    for &(pos, angle) in profile(scene.bevel_top.as_ref().map_or("", |b| b.preset.as_str())) {
        let ring = inset(outer, rings, pos * width);
        let tilt = rad(angle.abs());
        for (((&a, &b), (&c, &d)), n) in edges(&prev).zip(edges(&ring)).zip(&normals) {
            let Some([x, y]) = n else { continue };
            let normal = [
                sx * x * sin(tilt) * angle.signum(),
                sy * y * sin(tilt) * angle.signum(),
                cos(tilt),
            ];
            out.push(json!({"path":poly([a,b,d,c]),"color":relative(normal)}));
        }
        prev = ring;
    }
    let cap = |first: &Ring| {
        std::iter::once(first)
            .chain(holes)
            .map(|r| poly(r.iter().copied()))
            .collect::<Vec<_>>()
            .join(" ")
    };
    out.push(front_face(input, cap(&prev), hex(face, alpha), false));
    let shadow = cap(outer);
    if let Some(color) = input.stroke_color.as_deref().filter(|c| !c.is_empty()) {
        out.push(json!({"path":shadow,"color":"transparent","stroke":color,"strokeWidthPx":input.stroke_width_px.unwrap_or(1.)}));
    }
    Some(json!({"faces":out,"shadowPath":shadow,"flat":true}))
}
fn mean(vertices: &[V]) -> V {
    vertices
        .iter()
        .fold([0.; 3], |acc, &v| zip(acc, v, |a, b| a + b))
        .map(|v| v / vertices.len() as f64)
}
fn extrusion(input: &Shape, rings: &[Ring]) -> Option<Value> {
    let scene = &input.scene;
    let camera = camera(scene)?;
    if rings.is_empty() || input.depth_px < 0. {
        return None;
    }
    let m = camera_matrix(camera.rotation);
    let center = [input.w / 2., input.h / 2.];
    let [cx, cy] = center;
    let [eye_x, eye_y, eye_z] = camera.eye;
    let [ox, oy] = camera.origin;
    let (x0, y0) = (ox * input.w, oy * input.h);
    let (dx, dy) = (cos(camera.skew_angle), sin(camera.skew_angle));
    let skew = camera.skew;
    let project = |[x, y, z]: V| {
        if camera.parallel {
            [x - z * skew * dx + cx, y - z * skew * dy + cy]
        } else {
            let scale = eye_z / (eye_z - z).max(1.);
            [
                x0 + eye_x + (x - x0 - eye_x) * scale + cx,
                y0 + eye_y + (y - y0 - eye_y) * scale + cy,
            ]
        }
    };
    let facing = |normal, verts: &[V]| {
        let view = if camera.parallel {
            [skew * dx, skew * dy, 1.]
        } else {
            let [x, y, z] = mean(verts);
            [eye_x + x0 - x, eye_y + y0 - y, eye_z - z]
        };
        dot(normal, view) > 0.
    };
    let z = input.z_px;
    let back_z = z - input.depth_px;
    let wireframe = scene.material == "legacyWireframe";
    let mut front = vec![];
    let mut back = vec![];
    let mut walls = vec![];
    for ring in rings {
        let face = |z| {
            ring.iter()
                .map(|&[x, y]| apply(m, [x - cx, y - cy, z]))
                .collect::<Vec<_>>()
        };
        front.push(face(z));
        back.push(face(back_z));
        if !wireframe && input.depth_px > 0. {
            for (&[x, y], &[a, b]) in edges(ring) {
                let (x, y, a, b) = (x - cx, y - cy, a - cx, b - cy);
                let Some([nx, ny]) = outward(rings, [x, y], [a, b], center) else {
                    continue;
                };
                let normal = [nx, ny, 0.];
                let view = apply(m, normal);
                let verts =
                    [[x, y, z], [a, b, z], [a, b, back_z], [x, y, back_z]].map(|v| apply(m, v));
                if facing(view, &verts) {
                    let [_, _, depth] = mean(&verts);
                    walls.push((depth, verts, normal, view));
                }
            }
        }
    }
    let cap = |rings: &[Vec<V>]| {
        rings
            .iter()
            .map(|r| poly(r.iter().copied().map(project)))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let shadow = cap(&front);
    let mut out = vec![];
    if wireframe {
        let sw = input.stroke_width_px.unwrap_or(1.).max(0.75);
        let stroke = input.stroke_color.as_deref().unwrap_or("#000000");
        let line = |path: String| json!({"path":path,"color":"transparent","stroke":stroke,"strokeWidthPx":sw});
        out.push(line(cap(&back)));
        for (fr, br) in front.iter().zip(&back) {
            for ((&[px, py, _], &v, &[ax, ay, _]), &bv) in triples(fr).zip(br) {
                let [x, y, _] = v;
                let da = (atan2(y - py, x - px) - atan2(ay - y, ax - x)).abs();
                if da.min(2. * PI - da) < rad(20.) {
                    continue;
                }
                let mut path = poly([project(v), project(bv)]);
                path.truncate(path.len().saturating_sub(2));
                out.push(line(path));
            }
        }
        out.push(line(shadow));
        return Some(json!({"faces":out,"wireframe":true}));
    }
    // Legacy cameras move the object under stationary lights. Modern cameras
    // rotate with the rig, so diffuse lighting uses the unrotated normal.
    let legacy = skew > 0. || scene.camera_preset.starts_with("legacy");
    let front_base = rgb(&input.front_color);
    let side_base = rgb(scene
        .extrusion_color
        .as_deref()
        .unwrap_or(&input.side_color));
    let lights = rig(scene, false);
    let mat = material(&scene.material);
    let cap_mat = Material { spec: 0., ..mat };
    let shade =
        |base, normal, view, mat| lights.shade(base, if legacy { view } else { normal }, mat, view);
    let back_normal = apply(m, BACK);
    if facing(back_normal, back.first()?) {
        let color = shade(
            if legacy { side_base } else { front_base },
            BACK,
            back_normal,
            cap_mat,
        );
        out.push(json!({"path":cap(&back),"color":color}));
    }
    walls.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, verts, normal, view) in walls {
        out.push(json!({"path":poly(verts.map(project)),"color":shade(side_base,normal,view,mat)}));
    }
    let front_normal = apply(m, FRONT);
    if facing(front_normal, front.first()?) {
        let color = shade(front_base, FRONT, front_normal, cap_mat);
        out.push(front_face(input, shadow.clone(), color, true));
    }
    Some(json!({"faces":out,"shadowPath":shadow}))
}
fn build(value: &Value, flat: bool) -> Result<Value, String> {
    // The interior probe is quadratic. Bound aggregate work across all holes
    // and repeated stroke strings before allocating any projected faces.
    let mut count = 0;
    let rings = value
        .get("rings")
        .and_then(Value::as_array)
        .ok_or("missing outline")?;
    if rings.len() > 1024 {
        return Err("too many outline rings".into());
    }
    for r in rings {
        let pts = r.as_array().ok_or("invalid outline")?;
        count += pts.len();
        if count > 8192 || pts.len() % 2 != 0 {
            return Err("invalid or oversized outline".into());
        }
    }
    if value
        .get("strokeColor")
        .and_then(Value::as_str)
        .is_some_and(|s| s.len() > 256)
    {
        return Err("stroke color too long".into());
    }
    let mut input: Shape = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    let rings: Vec<Ring> = std::mem::take(&mut input.rings)
        .into_iter()
        .map(|r| r.as_chunks::<2>().0.to_vec())
        .collect();
    Ok(if flat {
        bevel(&input, &rings)
    } else {
        extrusion(&input, &rings)
    }
    .unwrap_or_default())
}
pub fn wire(name: &str, args: &[Value], _: &dyn Host) -> Option<Result<Value, String>> {
    let first = arg(args, 0);
    let num = |i, d| arg(args, i).as_f64().unwrap_or(d);
    let text = first.as_str().unwrap_or_default();
    let scene =
        |i| serde_json::from_value::<Scene>(arg(args, i).clone()).map_err(|e| e.to_string());
    Some(match name {
        "extrusionFrontFace" => Ok(first
            .as_array()
            .and_then(|faces| {
                faces
                    .iter()
                    .find(|f| f.get("front") == Some(&Value::Bool(true)))
                    .or_else(|| {
                        faces
                            .iter()
                            .rev()
                            .find(|f| f.get("color").and_then(Value::as_str) != Some("transparent"))
                    })
            })
            .cloned()
            .unwrap_or_default()),
        "ellipseRing" => answer(sample_ring(
            Circle::new(arg(args, 3)),
            num(0, 0.),
            num(1, 0.),
            None,
            num(2, 48.),
        )),
        "roundRectRing" => answer(sample_ring(
            Circle::new(arg(args, 4)),
            num(0, 0.),
            num(1, 0.),
            Some(num(2, 0.)),
            num(3, 6.),
        )),
        "flattenSvgPath" => flatten_svg(text, num(1, 10.)).and_then(answer),
        "inPlaneRotationDeg" | "flatCameraMirror" => {
            scene(0).map(|s| flat_camera(&s, name == "flatCameraMirror").unwrap_or_default())
        }
        "bevelMaterialFaceColor" => scene(1).map(|s| Value::String(face_color(text, &s))),
        "buildExtrusion" | "buildBevelFaces" => build(first, name == "buildBevelFaces"),
        _ => return None,
    })
}
