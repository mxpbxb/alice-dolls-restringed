//! The base doll's boxes, read from the original `DollBase.getModelInstance`, and how they are drawn.
//!
//! The original is a 1.7 `ModelBiped`: a 64x32 texture, pixels, y down, feet at y = 24 and the mob
//! facing -z. Horizon's pose has the feet at the origin, blocks, y up, +x the mob's left and +z the
//! way it faces, which is that space turned 180 degrees about x and scaled by 1/16.

use mod_api::{BlockEntityDrawContext, Compound, Host, Identifier, ItemDisplayContext, ItemStack, MobRender, Tag};

const TEXTURE_W: f32 = 64.0;
const TEXTURE_H: f32 = 32.0;

/// One `ModelRenderer` box, in the original's terms.
#[derive(Clone, Copy, Debug)]
pub struct ModelBox {
    pub tex: [f32; 2],
    /// The corner `addBox` names, from the pivot.
    pub offset: [f32; 3],
    pub size: [f32; 3],
    pub inflate: f32,
    pub pivot: [f32; 3],
}

const fn part(tex: [f32; 2], offset: [f32; 3], size: [f32; 3], pivot: [f32; 3]) -> ModelBox {
    ModelBox {
        tex,
        offset,
        size,
        inflate: 0.0,
        pivot,
    }
}

const HEAD: ModelBox = part(
    [0.0, 0.0],
    [-2.0, -4.0, -2.0],
    [4.0, 4.0, 4.0],
    [0.0, 14.0, 0.0],
);
const BODY: ModelBox = part(
    [0.0, 8.0],
    [-2.0, 0.0, -1.0],
    [4.0, 5.0, 2.0],
    [0.0, 14.0, 0.0],
);
const RIGHT_ARM: ModelBox = part(
    [0.0, 15.0],
    [-2.0, -1.0, -1.0],
    [2.0, 4.0, 2.0],
    [-2.0, 15.0, 0.0],
);
const LEFT_ARM: ModelBox = part(
    [8.0, 15.0],
    [0.0, -1.0, -1.0],
    [2.0, 4.0, 2.0],
    [2.0, 15.0, 0.0],
);
const RIGHT_LEG: ModelBox = part(
    [0.0, 21.0],
    [-1.0, 0.0, -1.0],
    [2.0, 5.0, 2.0],
    [-1.0, 19.0, 0.0],
);
const LEFT_LEG: ModelBox = part(
    [8.0, 21.0],
    [-1.0, 0.0, -1.0],
    [2.0, 5.0, 2.0],
    [1.0, 19.0, 0.0],
);
const SKIRT_1: ModelBox = part(
    [16.0, 0.0],
    [-3.0, 4.0, -2.0],
    [6.0, 2.0, 4.0],
    [0.0, 14.0, 0.0],
);
const SKIRT_2: ModelBox = part(
    [16.0, 6.0],
    [-4.0, 6.0, -3.0],
    [8.0, 2.0, 6.0],
    [0.0, 14.0, 0.0],
);
const RIBBON: ModelBox = ModelBox {
    tex: [36.0, 0.0],
    offset: [-3.0, -1.2, -0.8],
    size: [6.0, 3.0, 1.0],
    inflate: 0.1,
    pivot: [0.0, 10.0, 2.0],
};
/// The ribbon's tilt, about x through its pivot, on top of the head's turn.
const RIBBON_TILT: f32 = 30.0;

/// A point of the original's model space in Horizon's pose.
pub fn to_pose(p: [f32; 3]) -> [f32; 3] {
    [p[0] / 16.0, (24.0 - p[1]) / 16.0, -p[2] / 16.0]
}

/// One quad: top left, bottom left, bottom right, top right seen from outside, and its UVs on
/// `draw_quad`'s 0 to 16 scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub corners: [[f32; 3]; 4],
    pub uv: [f32; 4],
}

/// The six faces of a box of the base doll's 64x32 texture.
pub fn faces(b: &ModelBox) -> [Face; 6] {
    faces_on(b, [TEXTURE_W, TEXTURE_H])
}

/// The six faces of a box, with vanilla's box unwrap, on a texture `tex` pixels across and down.
pub fn faces_on(b: &ModelBox, tex: [f32; 2]) -> [Face; 6] {
    let scaled_uv = |u0: f32, v0: f32, u1: f32, v1: f32| {
        let (su, sv) = (16.0 / tex[0], 16.0 / tex[1]);
        [u0 * su, v0 * sv, u1 * su, v1 * sv]
    };
    let [u, v] = b.tex;
    let [w, h, d] = b.size;
    let i = b.inflate;
    let low = [
        b.pivot[0] + b.offset[0] - i,
        b.pivot[1] + b.offset[1] - i,
        b.pivot[2] + b.offset[2] - i,
    ];
    let high = [
        low[0] + w + 2.0 * i,
        low[1] + h + 2.0 * i,
        low[2] + d + 2.0 * i,
    ];
    let (a, c) = (to_pose(low), to_pose(high));
    // Model y and z run the other way in the pose.
    let (x0, x1) = (a[0], c[0]);
    let (y1, y0) = (a[1], c[1]);
    let (z1, z0) = (a[2], c[2]);
    [
        // Front (+z).
        Face {
            corners: [[x0, y1, z1], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1]],
            uv: scaled_uv(u + d, v + d, u + d + w, v + d + h),
        },
        // Back (-z).
        Face {
            corners: [[x1, y1, z0], [x1, y0, z0], [x0, y0, z0], [x0, y1, z0]],
            uv: scaled_uv(u + d + w + d, v + d, u + d + w + d + w, v + d + h),
        },
        // The doll's left (+x).
        Face {
            corners: [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]],
            uv: scaled_uv(u + d + w, v + d, u + d + w + d, v + d + h),
        },
        // The doll's right (-x).
        Face {
            corners: [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
            uv: scaled_uv(u, v + d, u + d, v + d + h),
        },
        // Top.
        Face {
            corners: [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
            uv: scaled_uv(u + d, v, u + d + w, v + d),
        },
        // Bottom.
        Face {
            corners: [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
            uv: scaled_uv(u + d + w, v, u + d + w + w, v + d),
        },
    ]
}

/// False when nothing could be drawn: the sprite is not in the atlas.
fn draw_box(draw: &mut dyn BlockEntityDrawContext, sprite: &str, b: &ModelBox, tint: u32) -> bool {
    let mut drawn = false;
    for face in faces(b) {
        drawn |= draw.quad(sprite, face.corners, face.uv, tint);
    }
    drawn
}

/// Draws a box turned about x through its own pivot.
fn draw_swung(
    draw: &mut dyn BlockEntityDrawContext,
    sprite: &str,
    b: &ModelBox,
    degrees: f32,
    tint: u32,
) {
    draw.push();
    draw.rotate_about([1.0, 0.0, 0.0], degrees, to_pose(b.pivot));
    draw_box(draw, sprite, b, tint);
    draw.pop();
}

fn draw_held(host: &dyn Host, draw: &mut dyn BlockEntityDrawContext, item: &str) {
    if let Some(key) = Identifier::parse(item)
        .ok()
        .and_then(|id| host.item_key(&id))
    {
        draw.item(
            &ItemStack::of(key),
            ItemDisplayContext::ThirdPersonRightHand,
            None,
            0,
        );
    }
}

/// [`draw_held`], a bow as far drawn as `pull` says: the picture a player's own has then.
fn draw_drawn(host: &dyn Host, draw: &mut dyn BlockEntityDrawContext, item: &str, pull: Option<f32>) {
    let Some(pull) = pull else { return draw_held(host, draw, item) };
    let Some(key) = Identifier::parse(item).ok().and_then(|id| host.item_key(&id)) else { return };
    let mut stack = ItemStack::of(key);
    let look: Compound = [("minecraft:item_model".into(), Tag::String(format!("{item}_drawn_{}", frame(pull)).as_str().into()))].into();
    let _ = stack.apply_components(&look);
    draw.item(&stack, ItemDisplayContext::ThirdPersonRightHand, None, 0);
}

/// Which of a bow's three pictures shows it drawn so far.
fn frame(pull: f32) -> u8 {
    if pull >= 0.9 { 2 } else { u8::from(pull >= 0.65) }
}

/// The Pacifier on a doll's mouth, as its preview put it: its 3D model turned to face her front, its
/// back on her face and its nub at her mouth, two fifths of her head across.
fn draw_pacifier(_host: &dyn Host, draw: &mut dyn BlockEntityDrawContext, head: &ModelBox) {
    const ACROSS: f32 = 14.0;
    const NUB: [f32; 2] = [8.0, 9.5];
    const BACK: f32 = 9.0;
    let s = head.size[0] * 0.4 / ACROSS;
    let cx = head.pivot[0] + head.offset[0] + head.size[0] / 2.0;
    let chin = 24.0 - (head.pivot[1] + head.offset[1] + head.size[1]);
    let mouth = chin + head.size[1] / 8.0;
    let face = -(head.pivot[2] + head.offset[2]);
    let place = |p: [f32; 3]| {
        let (x, y, z) = (16.0 - p[0], p[1], 16.0 - p[2]);
        [
            ((x - (16.0 - NUB[0])) * s + cx) / 16.0,
            ((y - NUB[1]) * s + mouth) / 16.0,
            ((z - (16.0 - BACK)) * s + face) / 16.0,
        ]
    };
    for (corners, uv) in crate::pacifier_model::FACES.iter() {
        draw.quad(super::PACIFIER_SPRITE, corners.map(place), *uv, 0xFF_FF_FF);
    }
}

/// Draws the doll for one frame.
pub fn draw_doll(
    host: &dyn Host,
    mob: &MobRender<'_>,
    draw: &mut dyn BlockEntityDrawContext,
    sprite: &str,
    held: &str,
) -> bool {
    // The vanilla hurt flash: red while it lasts.
    let tint = if mob.hurt_time > 0 || mob.death_time > 0 {
        0xFF_80_80
    } else {
        0xFF_FF_FF
    };

    draw.push();
    if mob.death_time > 0 {
        // Vanilla tips a dying mob over 20 ticks.
        let tipped = ((mob.death_time as f32 + mob.partial - 1.0) / 20.0 * 1.6)
            .sqrt()
            .min(1.0);
        draw.rotate_about([0.0, 0.0, 1.0], tipped * 90.0, [0.0, 0.0, 0.0]);
    }

    let phase = mob.walk_position * 0.6662;
    let leg = phase.cos() * 1.4 * mob.walk_speed;
    let arm = (phase + std::f32::consts::PI).cos() * mob.walk_speed;
    let degrees = |radians: f32| radians.to_degrees();
    // `ModelBiped.setupAttackAnimation`: the right arm chops forward and back over a swing.
    let swing = super::swing_of(mob.id);
    let arm = if swing > 0.0 {
        let eased = 1.0 - (1.0 - swing).powi(4);
        let pi = std::f32::consts::PI;
        arm - ((eased * pi).sin() * 1.2 + (swing * pi).sin() * 0.525)
    } else {
        arm
    };
    let left_arm = (phase + std::f32::consts::PI).cos() * mob.walk_speed;

    if !draw_box(draw, sprite, &BODY, tint) {
        draw.pop();
        return false;
    }
    draw_box(draw, sprite, &SKIRT_1, tint);
    draw_box(draw, sprite, &SKIRT_2, tint);
    draw_swung(draw, sprite, &RIGHT_LEG, degrees(leg), tint);
    draw_swung(draw, sprite, &LEFT_LEG, degrees(-leg), tint);
    draw_swung(draw, sprite, &RIGHT_ARM, degrees(arm), tint);
    draw_swung(draw, sprite, &LEFT_ARM, degrees(-left_arm), tint);

    // `getHeldItem`: the doll's item in the right hand, moving with that arm.
    draw.push();
    draw.rotate_about([1.0, 0.0, 0.0], degrees(arm), to_pose(RIGHT_ARM.pivot));
    draw.translate(to_pose([-3.0, 19.0, 0.0]));
    draw.rotate_about([1.0, 0.0, 0.0], 90.0, [0.0, 0.0, 0.0]);
    // `ItemInHandLayer` turns the item half round about its own up axis too: without it an axe's
    // blade faced the doll. (A sword or pickaxe looks the same either way.)
    draw.rotate_about([0.0, 1.0, 0.0], 180.0, [0.0, 0.0, 0.0]);
    draw.scale([0.6, 0.6, 0.6]);
    draw_held(host, draw, held);
    draw.pop();

    // The head and what hangs from it turn together.
    let neck = to_pose(HEAD.pivot);
    draw.push();
    draw.rotate_about([0.0, 1.0, 0.0], -mob.head_yaw, neck);
    draw.rotate_about([1.0, 0.0, 0.0], mob.pitch, neck);
    draw_box(draw, sprite, &HEAD, tint);
    if super::pacifier_on(mob.id) {
        draw_pacifier(host, draw, &HEAD);
    }
    draw_swung(draw, sprite, &RIBBON, RIBBON_TILT, tint);
    draw.pop();

    draw.pop();
    true
}

// ---- The extra dolls' own models (touhou_alice_extras: `getModelInstance`) ----

/// Which of the original `ModelBiped` parts a box is, or hangs from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Head,
    Headwear,
    Body,
    RightArm,
    LeftArm,
    RightLeg,
    LeftLeg,
}

/// One `ModelAliceDoll.addBox`: a part (`child` false) or an accessory hanging from one. Its corner
/// and pivot are in the model's own space, as the original wrote them; `rot` is its fixed turn in
/// degrees (an accessory's; a part's is its pose).
#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub role: Role,
    pub child: bool,
    pub b: ModelBox,
    pub rot: [f32; 3],
}

/// A doll drawn from its own boxes.
#[derive(Debug)]
pub struct Model {
    /// The texture's size in pixels.
    pub tex: [f32; 2],
    pub parts: &'static [Part],
    /// How far the legs swing: the giant Goliath's half as far (`VENTI`).
    pub leg_angle: f32,
    /// How big the held item is drawn.
    pub item_scale: f32,
    /// How big the whole doll is drawn, from her feet.
    pub scale: f32,
}

/// How a doll is drawn.
#[derive(Debug)]
pub enum Look {
    Base,
    Boxes(&'static Model),
}

/// `addBox(texX, texY, mirror, x, y, z, w, h, d, scale, pivotX, pivotY, pivotZ, rotX, rotY, rotZ, ..)`
/// (`mirror` is set after the box is made, so the original never mirrored anything).
#[allow(clippy::too_many_arguments)]
const fn bx(
    role: Role,
    child: bool,
    tex: [f32; 2],
    offset: [f32; 3],
    size: [f32; 3],
    inflate: f32,
    pivot: [f32; 3],
    rot: [f32; 3],
) -> Part {
    Part {
        role,
        child,
        b: ModelBox {
            tex,
            offset,
            size,
            inflate,
            pivot,
        },
        rot,
    }
}

use Role::{Body, Head, Headwear, LeftArm, LeftLeg, RightArm, RightLeg};

const NO_TURN: [f32; 3] = [0.0, 0.0, 0.0];

/// The parts the tall dolls (`TALL`) share.
const TALL_HEAD: Part = bx(
    Head,
    false,
    [0.0, 0.0],
    [-3.0, -6.0, -3.0],
    [6.0, 6.0, 6.0],
    0.0,
    [0.0, 8.0, 0.0],
    NO_TURN,
);
const TALL_HEADWEAR: Part = bx(
    Headwear,
    false,
    [24.0, 0.0],
    [-3.0, -6.0, -3.0],
    [6.0, 6.0, 6.0],
    0.375,
    [0.0, 8.0, 0.0],
    NO_TURN,
);
const TALL_BODY: Part = bx(
    Body,
    false,
    [0.0, 12.0],
    [-3.0, 0.0, -1.5],
    [6.0, 7.0, 3.0],
    0.0,
    [0.0, 8.0, 0.0],
    NO_TURN,
);
const TALL_CHEST: Part = bx(
    Body,
    true,
    [0.0, 24.0],
    [-3.0, 1.5, -1.0],
    [6.0, 3.0, 2.0],
    0.0,
    [0.0, 8.0, 0.0],
    [-20.0, 0.0, 0.0],
);
const TALL_RIGHT_ARM: Part = bx(
    RightArm,
    false,
    [30.0, 12.0],
    [-2.0, -1.0, -1.0],
    [2.0, 7.0, 2.0],
    0.0,
    [-3.0, 9.0, 0.0],
    NO_TURN,
);
const TALL_LEFT_ARM: Part = bx(
    LeftArm,
    false,
    [30.0, 12.0],
    [0.0, -1.0, -1.0],
    [2.0, 7.0, 2.0],
    0.0,
    [3.0, 9.0, 0.0],
    NO_TURN,
);
const TALL_RIGHT_LEG: Part = bx(
    RightLeg,
    false,
    [18.0, 12.0],
    [-3.0, 0.0, -1.5],
    [3.0, 8.0, 3.0],
    0.0,
    [0.0, 16.0, 0.0],
    NO_TURN,
);
const TALL_LEFT_LEG: Part = bx(
    LeftLeg,
    false,
    [18.0, 12.0],
    [0.0, 0.0, -1.5],
    [3.0, 8.0, 3.0],
    0.0,
    [0.0, 16.0, 0.0],
    NO_TURN,
);
const TALL_SKIRT: [Part; 3] = [
    bx(
        Body,
        true,
        [0.0, 29.0],
        [-3.0, 0.0, -2.0],
        [6.0, 1.0, 4.0],
        0.0,
        [0.0, 14.0, 0.0],
        NO_TURN,
    ),
    bx(
        Body,
        true,
        [0.0, 34.0],
        [-4.0, 0.0, -3.0],
        [8.0, 2.0, 6.0],
        0.0,
        [0.0, 15.0, 0.0],
        NO_TURN,
    ),
    bx(
        Body,
        true,
        [0.0, 42.0],
        [-5.0, 0.0, -4.0],
        [10.0, 3.0, 8.0],
        0.0,
        [0.0, 17.0, 0.0],
        NO_TURN,
    ),
];

/// Every character doll is drawn 7% under its model's own size; Goliath keeps his.
pub const CHARACTER_SHRINK: f32 = 0.93;

pub fn drawn_scale(model: &Model) -> f32 {
    if std::ptr::eq(model, &GOLIATH) { model.scale } else { model.scale * CHARACTER_SHRINK }
}

pub static MARISA: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        TALL_HEAD,
        bx(
            Head,
            true,
            [22.0, 23.0],
            [-5.0, -4.8, -6.0],
            [10.0, 1.0, 11.0],
            0.0,
            [0.0, 8.0, 0.0],
            [-8.520_71, 0.0, 0.0],
        ),
        bx(
            Head,
            true,
            [38.0, 12.0],
            [-2.0, -7.5, -3.0],
            [4.0, 3.0, 5.0],
            0.0,
            [0.0, 8.0, 0.0],
            [-10.650_888, 0.0, 0.0],
        ),
        bx(
            Head,
            true,
            [48.0, 5.0],
            [-1.0, -8.5, -2.0],
            [2.0, 1.0, 5.0],
            0.0,
            [0.0, 8.0, 0.0],
            [-10.650_888, 0.0, 0.0],
        ),
        TALL_HEADWEAR,
        TALL_BODY,
        TALL_CHEST,
        TALL_SKIRT[0],
        TALL_SKIRT[1],
        TALL_SKIRT[2],
        TALL_RIGHT_ARM,
        TALL_LEFT_ARM,
        TALL_RIGHT_LEG,
        TALL_LEFT_LEG,
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 1.0,
};

pub static REIMU: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        TALL_HEAD,
        bx(
            Head,
            true,
            [38.0, 19.0],
            [-4.0, -1.0, -1.0],
            [8.0, 1.0, 4.0],
            0.0,
            [0.0, 2.0, 3.0],
            [-66.63, 0.0, 0.0],
        ),
        bx(
            Head,
            true,
            [38.0, 12.0],
            [-1.0, -1.0, 0.0],
            [2.0, 1.0, 6.0],
            0.0,
            [0.0, 2.0, 4.0],
            [-80.94, 0.0, 0.0],
        ),
        TALL_HEADWEAR,
        TALL_BODY,
        TALL_CHEST,
        TALL_SKIRT[0],
        TALL_SKIRT[1],
        TALL_SKIRT[2],
        TALL_RIGHT_ARM,
        TALL_LEFT_ARM,
        TALL_RIGHT_LEG,
        TALL_LEFT_LEG,
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 1.0,
};

pub static AYA: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        TALL_HEAD,
        bx(
            Head,
            true,
            [24.0, 32.0],
            [-1.0, -7.5, -1.0],
            [2.0, 2.0, 2.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 45.0, 0.0],
        ),
        TALL_HEADWEAR,
        bx(
            Body,
            false,
            [0.0, 12.0],
            [-3.0, 0.0, -1.5],
            [6.0, 8.0, 3.0],
            0.0,
            [0.0, 8.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [24.0, 12.0],
            [-3.0, 1.5, -1.0],
            [6.0, 3.0, 2.0],
            0.0,
            [0.0, 8.0, 0.0],
            [-15.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [24.0, 17.0],
            [-4.0, 1.0, -2.0],
            [8.0, 3.0, 4.0],
            0.0,
            [0.0, 14.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [24.0, 24.0],
            [-4.5, 3.0, -3.0],
            [9.0, 2.0, 6.0],
            0.0,
            [0.0, 14.0, 0.0],
            NO_TURN,
        ),
        bx(
            RightArm,
            false,
            [0.0, 23.0],
            [-2.0, -1.0, -1.0],
            [2.0, 7.0, 2.0],
            0.0,
            [-3.0, 9.0, 0.0],
            NO_TURN,
        ),
        bx(
            LeftArm,
            false,
            [8.0, 23.0],
            [0.0, -1.0, -1.0],
            [2.0, 7.0, 2.0],
            0.0,
            [3.0, 9.0, 0.0],
            NO_TURN,
        ),
        bx(
            RightLeg,
            false,
            [0.0, 32.0],
            [-1.0, 0.0, -1.5],
            [3.0, 8.0, 3.0],
            0.0,
            [-2.0, 16.0, 0.0],
            NO_TURN,
        ),
        bx(
            LeftLeg,
            false,
            [12.0, 32.0],
            [-2.0, 0.0, -1.5],
            [3.0, 8.0, 3.0],
            0.0,
            [2.0, 16.0, 0.0],
            NO_TURN,
        ),
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 1.0,
};

/// A mermaid: a tail, no legs.
pub static WAKASAGI: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        TALL_HEAD,
        bx(
            Head,
            true,
            [48.0, 0.0],
            [-2.5, -1.0, -1.0],
            [2.0, 1.0, 3.0],
            0.0,
            [-2.0, 5.0, -1.0],
            [-76.15, 0.0, -25.56],
        ),
        bx(
            Head,
            true,
            [48.0, 0.0],
            [0.0, -1.0, -1.0],
            [2.0, 1.0, 3.0],
            0.0,
            [2.5, 5.0, -1.0],
            [-76.15, 0.0, 25.56],
        ),
        TALL_HEADWEAR,
        TALL_BODY,
        TALL_CHEST,
        bx(
            Body,
            true,
            [0.0, 29.0],
            [-3.0, 0.0, -2.0],
            [6.0, 1.0, 5.0],
            0.0,
            [0.0, 15.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [22.0, 25.0],
            [-4.0, 0.0, -3.0],
            [8.0, 4.0, 6.0],
            0.0,
            [0.0, 15.5, 0.5],
            [9.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 42.0],
            [-3.0, 0.0, -4.0],
            [6.0, 7.0, 5.0],
            0.0,
            [0.0, 16.0, 2.0],
            [15.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [22.0, 42.0],
            [-2.0, 0.0, 0.0],
            [4.0, 4.0, 7.0],
            0.0,
            [0.0, 20.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [0.0, 54.0],
            [-1.5, -1.5, 0.0],
            [3.0, 3.0, 4.0],
            0.0,
            [0.0, 22.0, 6.0],
            [21.3, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [14.0, 54.0],
            [-4.0, 0.0, 1.0],
            [8.0, 1.0, 4.0],
            0.0,
            [0.0, 21.0, 7.0],
            [21.3, 0.0, 0.0],
        ),
        TALL_RIGHT_ARM,
        TALL_LEFT_ARM,
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 1.0,
};

/// Yuuka (`GRANDE`): a little taller, the head lower on the shoulders.
pub static YUUKA: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        bx(
            Head,
            false,
            [0.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.0,
            [0.0, 6.0, 0.0],
            NO_TURN,
        ),
        bx(
            Headwear,
            false,
            [24.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.375,
            [0.0, 6.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            false,
            [0.0, 12.0],
            [-3.0, 0.0, -1.5],
            [6.0, 8.0, 3.0],
            0.0,
            [0.0, 6.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [0.0, 24.0],
            [-3.0, 1.5, -1.0],
            [6.0, 4.0, 2.0],
            0.0,
            [0.0, 5.0, 0.0],
            [-20.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 30.0],
            [-3.0, 0.0, -2.0],
            [6.0, 1.0, 4.0],
            0.0,
            [0.0, 13.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [0.0, 35.0],
            [-4.0, 0.0, -3.0],
            [8.0, 2.0, 6.0],
            0.0,
            [0.0, 14.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [0.0, 43.0],
            [-5.0, 0.0, -4.5],
            [10.0, 5.0, 9.0],
            0.0,
            [0.0, 16.0, 0.0],
            NO_TURN,
        ),
        bx(
            RightArm,
            false,
            [30.0, 12.0],
            [-2.0, -1.0, -1.0],
            [2.0, 8.0, 2.0],
            0.0,
            [-3.0, 7.0, 0.0],
            NO_TURN,
        ),
        bx(
            LeftArm,
            false,
            [30.0, 12.0],
            [0.0, -1.0, -1.0],
            [2.0, 8.0, 2.0],
            0.0,
            [3.0, 7.0, 0.0],
            NO_TURN,
        ),
        bx(
            RightLeg,
            false,
            [18.0, 12.0],
            [-3.0, 0.0, -1.5],
            [3.0, 9.0, 3.0],
            0.0,
            [0.0, 15.0, 0.0],
            NO_TURN,
        ),
        bx(
            LeftLeg,
            false,
            [18.0, 12.0],
            [0.0, 0.0, -1.5],
            [3.0, 9.0, 3.0],
            0.0,
            [0.0, 15.0, 0.0],
            NO_TURN,
        ),
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 1.0,
};

/// Goliath (`VENTI`): nearly three blocks tall, on a 128x128 texture.
pub static GOLIATH: Model = Model {
    tex: [128.0, 128.0],
    parts: &[
        bx(
            Head,
            false,
            [0.0, 0.0],
            [-4.0, -8.0, -4.0],
            [8.0, 8.0, 8.0],
            0.0,
            [0.0, -12.0, 0.0],
            NO_TURN,
        ),
        bx(
            Head,
            true,
            [64.0, 17.0],
            [-7.0, -1.0, 0.0],
            [11.0, 4.0, 1.0],
            0.0,
            [0.0, -20.0, 4.0],
            [28.822, 0.0, -21.302],
        ),
        bx(
            Head,
            true,
            [64.0, 17.0],
            [-4.0, -1.0, 0.0],
            [11.0, 4.0, 1.0],
            0.0,
            [0.0, -20.0, 4.0],
            [28.822, 0.0, 21.302],
        ),
        bx(
            Head,
            true,
            [64.0, 0.0],
            [-4.0, -1.0, -4.0],
            [8.0, 9.0, 8.0],
            0.5,
            [0.0, -12.0, 0.0],
            [14.911, 0.0, 0.0],
        ),
        bx(
            Headwear,
            false,
            [32.0, 0.0],
            [-4.0, -8.0, -4.0],
            [8.0, 8.0, 8.0],
            0.5,
            [0.0, -12.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            false,
            [0.0, 40.0],
            [-4.0, 0.0, -2.0],
            [8.0, 7.0, 4.0],
            0.0,
            [0.0, -12.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [0.0, 51.0],
            [-3.0, 7.0, -2.0],
            [6.0, 5.0, 4.0],
            0.0,
            [0.0, -12.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [0.0, 60.0],
            [-4.0, 12.0, -2.0],
            [8.0, 4.0, 5.0],
            0.0,
            [0.0, -12.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [28.0, 16.0],
            [-4.0, 1.6, -1.5],
            [8.0, 5.0, 2.0],
            0.0,
            [0.0, -12.0, 0.0],
            [-22.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 69.0],
            [-5.0, 14.0, -3.0],
            [10.0, 1.0, 7.0],
            0.0,
            [0.0, -12.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [0.0, 77.0],
            [-6.0, 15.0, -4.0],
            [12.0, 2.0, 9.0],
            0.0,
            [0.0, -12.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [0.0, 88.0],
            [-7.0, 17.0, -5.0],
            [14.0, 3.0, 11.0],
            0.0,
            [0.0, -12.0, 0.0],
            NO_TURN,
        ),
        bx(
            Body,
            true,
            [0.0, 102.0],
            [-8.0, 20.0, -6.0],
            [16.0, 4.0, 13.0],
            0.0,
            [0.0, -12.0, 0.0],
            NO_TURN,
        ),
        bx(
            RightArm,
            false,
            [16.0, 16.0],
            [-3.0, -1.0, -1.5],
            [3.0, 14.0, 3.0],
            0.0,
            [-4.0, -10.0, 0.0],
            NO_TURN,
        ),
        bx(
            RightArm,
            true,
            [28.0, 23.0],
            [-4.6, -2.0, -2.0],
            [5.0, 4.0, 4.0],
            0.0,
            [-4.0, -10.0, 0.0],
            [0.0, 0.0, -12.781],
        ),
        bx(
            RightArm,
            true,
            [28.0, 31.0],
            [-3.0, 10.0, -1.5],
            [3.0, 1.0, 3.0],
            0.5,
            [-4.0, -10.0, 0.0],
            NO_TURN,
        ),
        bx(
            LeftArm,
            false,
            [16.0, 16.0],
            [0.0, -1.0, -1.5],
            [3.0, 14.0, 3.0],
            0.0,
            [4.0, -10.0, 0.0],
            NO_TURN,
        ),
        bx(
            LeftArm,
            true,
            [46.0, 23.0],
            [-0.4, -2.0, -2.0],
            [5.0, 4.0, 4.0],
            0.0,
            [4.0, -10.0, 0.0],
            [0.0, 0.0, 12.781],
        ),
        bx(
            LeftArm,
            true,
            [28.0, 31.0],
            [-1.0, 10.0, -1.5],
            [3.0, 1.0, 3.0],
            0.5,
            [5.0, -10.0, 0.0],
            NO_TURN,
        ),
        bx(
            RightLeg,
            false,
            [0.0, 16.0],
            [-2.0, 4.0, 0.0],
            [4.0, 20.0, 4.0],
            0.0,
            [-2.0, 0.0, -2.0],
            NO_TURN,
        ),
        bx(
            LeftLeg,
            false,
            [0.0, 16.0],
            [2.0, 4.0, 0.0],
            [4.0, 20.0, 4.0],
            0.0,
            [-2.0, 0.0, -2.0],
            NO_TURN,
        ),
    ],
    leg_angle: 0.7,
    item_scale: 1.5,
    scale: 1.0,
};

// Yukari, Patchouli and Alice: mxpbxb's Blockbench models, by `bb_to_rust.py`.

pub static YUKARI: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        bx(
            Head,
            false,
            [0.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Head,
            true,
            [26.0, 26.0],
            [-4.0, -4.8, -4.0],
            [8.0, 1.0, 8.0],
            0.0,
            [0.0, 8.0, 0.0],
            [-8.5207, 0.0, 0.0],
        ),
        bx(
            Headwear,
            false,
            [24.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.375,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [50.0, 57.0],
            [-1.0, 2.0, 1.0],
            [6.0, 1.0, 0.0],
            0.0,
            [-2.0, 0.0, -5.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [56.0, 57.0],
            [2.0, 1.0, 1.0],
            [1.0, 2.0, 0.0],
            0.0,
            [-2.0, 0.0, -5.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [56.0, 57.0],
            [1.0, 1.0, 1.0],
            [1.0, 2.0, 0.0],
            0.0,
            [-2.0, 0.0, -5.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [56.0, 57.0],
            [-2.0, 0.0, 1.0],
            [1.0, 3.0, 0.0],
            0.0,
            [-2.0, 0.0, -5.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [56.0, 57.0],
            [3.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
            0.0,
            [-2.0, 0.0, -5.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [56.0, 57.0],
            [4.0, -1.0, 1.0],
            [1.0, 1.0, 0.0],
            0.0,
            [-2.0, 0.0, -5.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [56.0, 57.0],
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
            0.0,
            [-2.0, 0.0, -5.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [56.0, 57.0],
            [-1.0, -1.0, 1.0],
            [1.0, 1.0, 0.0],
            0.0,
            [-2.0, 0.0, -5.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [56.0, 57.0],
            [5.0, 0.0, 1.0],
            [1.0, 3.0, 0.0],
            0.0,
            [-2.0, 0.0, -5.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            false,
            [0.0, 12.0],
            [-3.0, 0.0, -1.5],
            [6.0, 7.0, 3.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 24.0],
            [-3.0, 1.5, -1.0],
            [6.0, 3.0, 2.0],
            0.0,
            [0.0, 8.0, 0.0],
            [-20.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 29.0],
            [-3.0, 6.0, -2.0],
            [6.0, 1.0, 4.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 34.0],
            [-4.0, 7.0, -3.0],
            [8.0, 2.0, 6.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 42.0],
            [-5.0, 9.0, -4.0],
            [10.0, 3.0, 8.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            RightArm,
            false,
            [30.0, 12.0],
            [-2.0, -1.0, -1.0],
            [2.0, 7.0, 2.0],
            0.0,
            [-3.0, 9.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            LeftArm,
            false,
            [30.0, 12.0],
            [0.0, -1.0, -1.0],
            [2.0, 7.0, 2.0],
            0.0,
            [3.0, 9.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            RightLeg,
            false,
            [18.0, 12.0],
            [-3.0, 0.0, -1.5],
            [3.0, 8.0, 3.0],
            0.0,
            [0.0, 16.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            LeftLeg,
            false,
            [18.0, 12.0],
            [0.0, 0.0, -1.5],
            [3.0, 8.0, 3.0],
            0.0,
            [0.0, 16.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    // A quarter taller than the other dolls.
    scale: 1.25,
};

pub static PATCHOULI: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        // Her hair strands hang from her head and turn with it.
        bx(
            Head,
            false,
            [0.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Head,
            true,
            [26.0, 26.0],
            [-4.0, -4.8, -4.0],
            [8.0, 1.0, 8.0],
            0.0,
            [0.0, 8.0, 0.0],
            [-8.5207, 0.0, 0.0],
        ),
        bx(
            Headwear,
            false,
            [24.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.375,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [49.0, 55.0],
            [2.0, -6.0, -4.0],
            [1.0, 2.0, 2.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [49.0, 55.0],
            [1.0, -5.0, -4.0],
            [1.0, 1.0, 2.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [50.0, 56.0],
            [2.0, -7.0, -4.0],
            [1.0, 1.0, 1.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            true,
            [49.0, 55.0],
            [1.0, -7.0, -4.0],
            [1.0, 1.0, 2.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Head,
            true,
            [48.0, 39.0],
            [1.0, -5.0, -2.0],
            [1.0, 9.0, 1.0],
            0.0,
            [-5.0, 9.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Head,
            true,
            [48.0, 39.0],
            [1.0, -5.0, -2.0],
            [1.0, 9.0, 1.0],
            0.0,
            [2.0, 9.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            false,
            [0.0, 12.0],
            [-3.0, 0.0, -1.5],
            [6.0, 7.0, 3.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 24.0],
            [-3.0, 1.5, -1.0],
            [6.0, 3.0, 2.0],
            0.0,
            [0.0, 8.0, 0.0],
            [-20.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 29.0],
            [-3.0, 6.0, -2.0],
            [6.0, 1.0, 4.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 34.0],
            [-4.0, 7.0, -3.0],
            [8.0, 2.0, 6.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [3.0, 44.0],
            [-4.0, 9.0, -3.0],
            [8.0, 5.0, 6.0],
            0.0,
            [0.0, 8.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            RightArm,
            false,
            [30.0, 12.0],
            [-2.0, -1.0, -1.0],
            [2.0, 7.0, 2.0],
            0.0,
            [-3.0, 9.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            LeftArm,
            false,
            [30.0, 12.0],
            [0.0, -1.0, -1.0],
            [2.0, 7.0, 2.0],
            0.0,
            [3.0, 9.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            RightLeg,
            false,
            [18.0, 12.0],
            [-3.0, 0.0, -1.5],
            [3.0, 8.0, 3.0],
            0.0,
            [0.0, 16.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            LeftLeg,
            false,
            [18.0, 12.0],
            [0.0, 0.0, -1.5],
            [3.0, 8.0, 3.0],
            0.0,
            [0.0, 16.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 1.0,
};

pub static ALICE: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        bx(
            Head,
            false,
            [0.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            false,
            [24.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.375,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            false,
            [0.0, 12.0],
            [-3.0, 0.0, -1.5],
            [6.0, 8.0, 3.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 24.0],
            [-3.0, 1.5, -1.0],
            [6.0, 4.0, 2.0],
            0.0,
            [0.0, 5.0, 0.0],
            [-20.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 30.0],
            [-3.0, 7.0, -2.0],
            [6.0, 1.0, 4.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 35.0],
            [-4.0, 8.0, -3.0],
            [8.0, 2.0, 6.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 43.0],
            [-5.0, 10.0, -4.5],
            [10.0, 5.0, 9.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            RightArm,
            false,
            [30.0, 12.0],
            [-2.0, -1.0, -1.0],
            [2.0, 8.0, 2.0],
            0.0,
            [-3.0, 7.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            LeftArm,
            false,
            [30.0, 12.0],
            [0.0, -1.0, -1.0],
            [2.0, 8.0, 2.0],
            0.0,
            [3.0, 7.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            RightLeg,
            false,
            [18.0, 12.0],
            [-3.0, 0.0, -1.5],
            [3.0, 9.0, 3.0],
            0.0,
            [0.0, 15.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            LeftLeg,
            false,
            [18.0, 12.0],
            [0.0, 0.0, -1.5],
            [3.0, 9.0, 3.0],
            0.0,
            [0.0, 15.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 1.0,
};

/// Satori (mxpbxb's `satori doll.bbmodel`): Alice's boxes in her own colours, three gold pieces
/// over her head, and her third eye on her chest (`SATORI_EYE`, drawn with its own texture).
pub static SATORI: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        bx(
            Head,
            false,
            [0.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Headwear,
            false,
            [24.0, 0.0],
            [-3.0, -6.0, -3.0],
            [6.0, 6.0, 6.0],
            0.375,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            false,
            [0.0, 12.0],
            [-3.0, 0.0, -1.5],
            [6.0, 8.0, 3.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 24.0],
            [-3.0, 1.5, -1.0],
            [6.0, 4.0, 2.0],
            0.0,
            [0.0, 5.0, 0.0],
            [-20.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 30.0],
            [-3.0, 7.0, -2.0],
            [6.0, 1.0, 4.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 35.0],
            [-4.0, 8.0, -3.0],
            [8.0, 2.0, 6.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            Body,
            true,
            [0.0, 43.0],
            [-5.0, 10.0, -4.5],
            [10.0, 5.0, 9.0],
            0.0,
            [0.0, 6.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            RightArm,
            false,
            [30.0, 12.0],
            [-2.0, -1.0, -1.0],
            [2.0, 8.0, 2.0],
            0.0,
            [-3.0, 7.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            LeftArm,
            false,
            [30.0, 12.0],
            [0.0, -1.0, -1.0],
            [2.0, 8.0, 2.0],
            0.0,
            [3.0, 7.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            RightLeg,
            false,
            [18.0, 12.0],
            [-3.0, 0.0, -1.5],
            [3.0, 9.0, 3.0],
            0.0,
            [0.0, 15.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        bx(
            LeftLeg,
            false,
            [18.0, 12.0],
            [0.0, 0.0, -1.5],
            [3.0, 9.0, 3.0],
            0.0,
            [0.0, 15.0, 0.0],
            [0.0, 0.0, 0.0],
        ),
        // Three small gold pieces lying over her head (the model's flat 1x1 planes, turned flat).
        bx(Head, true, [60.0, 3.0], [0.0, -1.0, 1.0], [1.0, 1.0, 0.0], 0.0, [1.0, -1.5, -2.0], [-92.5, 0.0, 0.0]),
        bx(Head, true, [60.0, 3.0], [0.0, -1.0, 1.0], [1.0, 1.0, 0.0], 0.0, [0.0, -1.5, -1.0], [-92.5, 0.0, 0.0]),
        bx(Head, true, [60.0, 3.0], [0.0, -1.0, 1.0], [1.0, 1.0, 0.0], 0.0, [2.0, -1.5, -1.0], [-92.5, 0.0, 0.0]),
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 0.85,
};

/// Satori's third eye: a 3-pixel cube on her chest (the model's 2, made bigger about its middle), hung from her body. Its front is the open 3rd
/// Eye's eye alone, without the ball's rim and shine (`entity/satori_eye`), its other faces the
/// eye's red.
pub const SATORI_EYE: ModelBox = ModelBox { tex: [39.0, 19.0], offset: [1.5, 1.5, -4.5], size: [3.0, 3.0, 3.0], inflate: 0.0, pivot: [0.0, 6.0, 0.0] };
pub const SATORI_EYE_SPRITE: &str = "alice_dolls:entity/satori_eye";

/// The third eye's faces: the eye filling the front (the middle 25 pixels of its texture, a square
/// round the eye alone), a corner of red on the rest.
fn draw_satori_eye(draw: &mut dyn BlockEntityDrawContext, tint: u32) {
    for (k, face) in faces_on(&SATORI_EYE, [64.0, 64.0]).into_iter().enumerate() {
        let uv = if k == 0 { [2.0, 2.0, 14.5, 14.5] } else { [0.5, 0.5, 1.5, 1.5] };
        draw.quad(SATORI_EYE_SPRITE, face.corners, uv, tint);
    }
}

/// Joon (mxpbxb's Blockbench model, on Yuuka's body): her hair in two drills, her sunglasses, her
/// hat, and her coat. Made from `JOON DOLL.bbmodel`: x the other way, y down from 24, each box
/// hanging from the part its group is (a sleeve from the arm it is on, the glasses from the head).
pub static JOON: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        bx(Head, false, [0.0, 0.0], [-3.0, -6.0, -3.0], [6.0, 6.0, 6.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Headwear, false, [24.0, 0.0], [-3.0, -6.0, -3.0], [6.0, 6.0, 6.0], 0.375, [0.0, 6.0, 0.0], NO_TURN),
        bx(Body, false, [0.0, 12.0], [-3.0, 0.0, -1.5], [6.0, 8.0, 3.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(RightArm, false, [30.0, 12.0], [-2.0, -1.0, -1.0], [2.0, 8.0, 2.0], 0.0, [-3.0, 7.0, 0.0], NO_TURN),
        bx(LeftArm, false, [30.0, 12.0], [0.0, -1.0, -1.0], [2.0, 8.0, 2.0], 0.0, [3.0, 7.0, 0.0], NO_TURN),
        bx(RightLeg, false, [18.0, 12.0], [-3.0, 0.0, -1.5], [3.0, 9.0, 3.0], 0.0, [0.0, 15.0, 0.0], NO_TURN),
        bx(LeftLeg, false, [18.0, 12.0], [0.0, 0.0, -1.5], [3.0, 9.0, 3.0], 0.0, [0.0, 15.0, 0.0], NO_TURN),
        // Her hair: a drill each side.
        bx(Head, true, [42.0, 1.0], [-1.0, -2.0, -1.0], [2.0, 1.0, 2.0], 0.0, [-4.0, 2.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [-1.0, -2.0, -1.0], [2.0, 4.0, 2.0], 0.0, [-5.0, 2.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [-1.0, -2.0, -1.0], [2.0, 4.0, 2.0], 0.0, [-5.0, 3.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -2.0, -1.0], [1.0, 4.0, 2.0], 0.0, [-6.0, 5.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -2.0, -1.0], [1.0, 4.0, 2.0], 0.0, [-6.0, 1.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -3.0, -1.0], [1.0, 5.0, 2.0], 0.0, [-6.0, 3.0, -1.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -3.0, -1.0], [1.0, 5.0, 2.0], 0.0, [-6.0, 3.0, 1.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -2.0, -1.0], [1.0, 4.0, 2.0], 0.0, [-7.0, 2.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -2.0, -1.0], [1.0, 4.0, 2.0], 0.0, [-7.0, 3.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [-1.0, -2.0, -1.0], [2.0, 1.0, 2.0], 0.0, [3.0, 2.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [-1.0, -2.0, -1.0], [2.0, 4.0, 2.0], 0.0, [6.0, 2.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [-1.0, -2.0, -1.0], [2.0, 4.0, 2.0], 0.0, [6.0, 3.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -2.0, -1.0], [1.0, 4.0, 2.0], 0.0, [5.0, 5.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -2.0, -1.0], [1.0, 4.0, 2.0], 0.0, [5.0, 1.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -3.0, -1.0], [1.0, 5.0, 2.0], 0.0, [5.0, 3.0, -1.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -3.0, -1.0], [1.0, 5.0, 2.0], 0.0, [5.0, 3.0, 1.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -2.0, -1.0], [1.0, 4.0, 2.0], 0.0, [4.0, 2.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [0.0, -2.0, -1.0], [1.0, 4.0, 2.0], 0.0, [4.0, 3.0, 0.0], NO_TURN),
        // Her sunglasses.
        bx(Head, true, [54.0, 16.0], [-1.0, -2.0, 1.0], [2.0, 2.0, 0.0], 0.0, [2.0, 2.0, -5.0], NO_TURN),
        bx(Head, true, [54.0, 16.0], [-1.0, -2.0, 1.0], [2.0, 1.0, 0.0], 0.0, [0.0, 2.0, -5.0], NO_TURN),
        bx(Head, true, [54.0, 16.0], [-1.0, -2.0, 1.0], [2.0, 1.0, 0.0], 0.0, [0.0, 2.0, -5.0], NO_TURN),
        bx(Head, true, [51.0, 12.0], [0.0, -2.0, 1.0], [0.0, 1.0, 4.0], 0.0, [-3.0, 2.0, -5.0], NO_TURN),
        bx(Head, true, [51.0, 12.0], [0.0, -2.0, 1.0], [0.0, 1.0, 4.0], 0.0, [3.0, 2.0, -5.0], NO_TURN),
        bx(Head, true, [54.0, 16.0], [-1.0, -2.0, 1.0], [2.0, 2.0, 0.0], 0.0, [-2.0, 2.0, -5.0], NO_TURN),
        // Her hat, and what is pinned to her hair.
        bx(Headwear, true, [48.0, 12.0], [-2.0, -2.0, -2.0], [4.0, 2.0, 4.0], 0.0, [0.0, 0.0, 0.0], NO_TURN),
        bx(Headwear, true, [50.0, 16.0], [-1.0, -2.0, -1.0], [2.0, 1.0, 2.0], 0.0, [0.0, -2.0, 0.0], NO_TURN),
        bx(Headwear, true, [11.0, 60.0], [0.0, -1.0, 0.0], [1.0, 1.0, 0.0], 0.0, [-6.0, 1.0, -2.0], NO_TURN),
        bx(Headwear, true, [11.0, 60.0], [0.0, -2.0, 0.0], [1.0, 3.0, 0.0], 0.0, [-7.0, 1.0, -2.0], NO_TURN),
        bx(Headwear, true, [11.0, 60.0], [0.0, -2.0, 0.0], [1.0, 3.0, 0.0], 0.0, [-5.0, 1.0, -2.0], NO_TURN),
        bx(Headwear, true, [11.0, 60.0], [0.0, -1.0, 0.0], [1.0, 1.0, 0.0], 0.0, [5.0, 1.0, -2.0], NO_TURN),
        bx(Headwear, true, [11.0, 60.0], [0.0, -2.0, 0.0], [1.0, 3.0, 0.0], 0.0, [4.0, 1.0, -2.0], NO_TURN),
        bx(Headwear, true, [11.0, 60.0], [0.0, -2.0, 0.0], [1.0, 3.0, 0.0], 0.0, [6.0, 1.0, -2.0], NO_TURN),
        bx(Headwear, true, [51.0, 27.0], [-1.0, -1.0, -1.0], [2.0, 1.0, 2.0], 0.0, [0.0, -2.0, 0.0], NO_TURN),
        // Her skirt, as Yuuka's, and her coat over it all.
        bx(Body, true, [0.0, 24.0], [-3.0, 1.5, -1.0], [6.0, 4.0, 2.0], 0.0, [0.0, 5.0, 0.0], [-20.0, 0.0, 0.0]),
        bx(Body, true, [0.0, 30.0], [-3.0, 0.0, -2.0], [6.0, 1.0, 4.0], 0.0, [0.0, 13.0, 0.0], NO_TURN),
        bx(Body, true, [0.0, 35.0], [-4.0, 0.0, -3.0], [8.0, 2.0, 6.0], 0.0, [0.0, 14.0, 0.0], NO_TURN),
        bx(Body, true, [0.0, 43.0], [-5.0, 0.0, -4.5], [10.0, 2.0, 9.0], 0.0, [0.0, 16.0, 0.0], NO_TURN),
        bx(Body, true, [41.0, 37.0], [-3.0, -8.0, -2.0], [6.0, 7.0, 4.0], 0.0, [0.0, 14.0, 0.0], NO_TURN),
        // The coat's sleeves.
        bx(RightArm, true, [44.0, 52.0], [-4.0, -8.0, -1.0], [2.0, 6.0, 2.0], 0.0, [-1.0, 14.0, 0.0], NO_TURN),
        bx(LeftArm, true, [45.0, 52.0], [-3.0, -8.0, -1.0], [2.0, 6.0, 2.0], 0.0, [6.0, 14.0, 0.0], NO_TURN),
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 1.0,
};

/// Turns what follows about `pivot` the way a `ModelRenderer` does (z, then y, then x), given in the
/// original's space: the pose has y and z the other way, so those two turn the other way.
fn turn(draw: &mut dyn BlockEntityDrawContext, pivot: [f32; 3], rot: [f32; 3]) {
    let at = to_pose(pivot);
    if rot[2] != 0.0 {
        draw.rotate_about([0.0, 0.0, 1.0], -rot[2], at);
    }
    if rot[1] != 0.0 {
        draw.rotate_about([0.0, 1.0, 0.0], -rot[1], at);
    }
    if rot[0] != 0.0 {
        draw.rotate_about([1.0, 0.0, 0.0], rot[0], at);
    }
}

/// How big a doll's model is at rest, in blocks from its feet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    /// The top of its head and what it wears on it.
    pub head: f32,
    /// The top of all of it.
    pub top: f32,
    /// How far it reaches behind its middle.
    pub back: f32,
}

pub fn measure(look: &Look) -> Size {
    let mut size = Size { head: 0.0, top: 0.0, back: 0.0 };
    let mut add = |b: &ModelBox, rot: [f32; 3], head: bool, scale: f32| {
        let turns = rot.map(|r| r.to_radians().sin_cos());
        for corner in 0..8 {
            let mut p = [0.0f32; 3];
            for (i, v) in p.iter_mut().enumerate() {
                *v = if corner >> i & 1 == 0 { b.offset[i] - b.inflate } else { b.offset[i] + b.size[i] + b.inflate };
            }
            // About x, then y, then z, as `turn` has a box turned.
            let [x, y, z] = p;
            let (sin, cos) = turns[0];
            let (y, z) = (y * cos - z * sin, y * sin + z * cos);
            let (sin, cos) = turns[1];
            let (x, z) = (x * cos + z * sin, z * cos - x * sin);
            let (sin, cos) = turns[2];
            let y = x * sin + y * cos;
            let at = to_pose([0.0, y + b.pivot[1], z + b.pivot[2]]);
            size.top = size.top.max(at[1] * scale);
            size.back = size.back.max(-at[2] * scale);
            if head {
                size.head = size.head.max(at[1] * scale);
            }
        }
    };
    match look {
        Look::Base => {
            for b in [&BODY, &SKIRT_1, &SKIRT_2, &RIGHT_ARM, &LEFT_ARM, &RIGHT_LEG, &LEFT_LEG] {
                add(b, NO_TURN, false, 1.0);
            }
            add(&HEAD, NO_TURN, true, 1.0);
            add(&RIBBON, [RIBBON_TILT, 0.0, 0.0], true, 1.0);
        }
        Look::Boxes(model) => {
            for p in model.parts {
                let rot = if p.child { p.rot } else { NO_TURN };
                add(&p.b, rot, matches!(p.role, Head | Headwear), drawn_scale(model));
            }
        }
    }
    size
}

/// How big the case on a back is drawn: the model is a block and more tall, so it is made smaller.
const CASE_SIZE: f32 = 0.55;
/// The tallest a doll is on a back: the room inside the case (18 of its pixels), a little less. A
/// taller doll is drawn smaller to fit.
const BACK_FIT: f32 = 17.0 / 16.0 * CASE_SIZE;
/// How far a doll reaches behind itself before the rest (wings, long hair) is let into the back.
const BACK_DEPTH: f32 = 0.22;

/// How big a doll of `size` is drawn on a back, one of `many`.
/// Two share the one case, each smaller.
fn back_scale(size: Size, many: usize) -> f32 {
    let share = if many > 1 { 0.7 } else { 1.0 };
    (BACK_FIT / size.top.max(0.01)).min(1.0) * share
}

/// The case a worn doll rides in on a back (the user's Blockbench model, `model.bbmodel`): its
/// boxes in the model's pixels, and whether each is glass. The model's +x goes toward the wearer
/// (its inner wall, at x 5, lies on their back, and the two frames go forward round their
/// shoulders as straps), +z across, +y up. All is black concrete but the outer panel, a glass
/// window the doll looks out of.
pub const CASE: [([f32; 3], [f32; 3], bool); 12] = [
    ([4.0, 9.0, 2.0], [5.0, 29.0, 16.0], false),
    ([-3.0, 10.0, 15.0], [4.0, 28.0, 16.0], false),
    ([-3.0, 9.0, 2.0], [4.0, 10.0, 16.0], false),
    ([-3.0, 28.0, 2.0], [4.0, 29.0, 16.0], false),
    ([-3.0, 10.0, 2.0], [4.0, 28.0, 3.0], false),
    // The straps: from the top, round the shoulders, reaching clear of the chest and down half
    // the body.
    ([-3.0, 27.0, 2.0], [14.0, 28.0, 3.0], false),
    ([13.0, 19.0, 2.0], [14.0, 28.0, 3.0], false),
    ([4.0, 19.0, 2.0], [14.0, 20.0, 3.0], false),
    ([13.0, 19.0, 15.0], [14.0, 28.0, 16.0], false),
    ([4.0, 19.0, 15.0], [14.0, 20.0, 16.0], false),
    ([-3.0, 27.0, 15.0], [14.0, 28.0, 16.0], false),
    ([-4.0, 10.0, 3.0], [-3.0, 28.0, 15.0], true),
];
/// Where the case's model meets the wearer: the middle across (z), the height drawn at a body's
/// middle (y), and its inner wall (x), which lies on the back.
const CASE_MID: [f32; 3] = [5.0, 19.0, 9.0];
/// The middle of the room inside, in the model's x, where the doll stands.
const CASE_INSIDE: f32 = 0.5;

/// A case box in the body's pixels (x across, y up from the feet, z forward; the back is at z -2),
/// `side` pixels across and `share` its size.
pub fn case_box(from: [f32; 3], to: [f32; 3], side: f32, share: f32) -> ([f32; 3], [f32; 3]) {
    let x = |mz: f32| side - (mz - CASE_MID[2]) * share;
    let y = |my: f32| 18.0 + (my - CASE_MID[1]) * share;
    let z = |mx: f32| -2.0 + (mx - CASE_MID[0]) * share;
    ([x(to[2]), y(from[1]), z(from[0])], [x(from[2]), y(to[1]), z(to[0])])
}

/// Whether a box of `CASE` is one of its straps (they reach forward of the back). On a back the
/// straps are drawn as `STRAPS` instead, laid round the body, whatever size the case is.
fn is_strap(to: [f32; 3]) -> bool {
    to[0] > CASE_MID[0]
}

/// How thick a strap is, in the body's pixels.
const STRAP: f32 = 0.7;

/// The straps on a back, in the body's pixels: on each side, over the shoulder (the body is 8
/// wide, 4 deep, 12 to 24 up), down the chest to the middle of the body, and down the back into
/// the case.
pub fn straps() -> Vec<([f32; 3], [f32; 3])> {
    let (lo, hi) = (18.0, 24.0 + STRAP);
    let (back, front) = (-2.0 - STRAP, 2.0 + STRAP);
    let mut out = Vec::new();
    for x in [[2.5, 3.5], [-3.5, -2.5]] {
        out.push(([x[0], hi - STRAP, back], [x[1], hi, front]));
        out.push(([x[0], lo, front - STRAP], [x[1], hi - STRAP, front]));
        out.push(([x[0], lo, back], [x[1], hi - STRAP, back + STRAP]));
    }
    out
}

/// The case drawn under `draw`'s body pose.
fn draw_case(draw: &mut dyn BlockEntityDrawContext, side: f32, share: f32) {
    let case = CASE.iter().filter(|(_, to, _)| !is_strap(*to)).map(|(from, to, glass)| (case_box(*from, *to, side, share), *glass));
    for ((a, b), glass) in case.chain(straps().into_iter().map(|ab| (ab, false))) {
        let sprite = if glass { "block/glass" } else { "block/black_concrete" };
        let face = |w: f32, h: f32| {
            let uv = if glass { [0.0, 0.0, 16.0, 16.0] } else { [0.0, 0.0, w.clamp(0.5, 16.0), h.clamp(0.5, 16.0)] };
            Some(mod_api::CubeFace::new(sprite).with_uv(uv))
        };
        let (dx, dy, dz) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
        draw.cube(a, b, [face(dx, dz), face(dx, dz), face(dx, dy), face(dx, dy), face(dz, dy), face(dz, dy)], 0xFF_FFFF);
    }
}

/// How big a player is drawn against an ordinary one (their `minecraft:scale`), told by how wide
/// they stand: 0.6 blocks at 1.
pub fn player_scale(host: &dyn Host, id: u32) -> f32 {
    host.entity(id)
        .and_then(|e| e.bounding_box(host))
        .map(|[lo, hi]| ((hi[0] - lo[0]) / 0.6) as f32)
        .filter(|s| s.is_finite())
        .map_or(1.0, |s| s.clamp(0.05, 16.0))
}

/// Where the `at`th of `many` things side by side on a player's back goes, as the Backpacks mod
/// places its backpack: how far across (blocks) and how big.
pub fn back_share(at: usize, many: usize) -> (f32, f32) {
    ((at as f32 - (many - 1) as f32 / 2.0) * 0.42, if many > 1 { 0.75 } else { 1.0 })
}

/// Draws a worn doll on a player's back, facing out behind them, the `i`th of `many`: `draw` at the
/// player's feet, `body` their body part as it is posed this frame.
pub fn draw_worn(
    host: &dyn Host,
    player: &MobRender<'_>,
    draw: &mut dyn BlockEntityDrawContext,
    doll: &super::Doll,
    body: Option<mod_api::PartPose>,
    i: usize,
    many: usize,
    shift: Option<(f32, f32)>,
) {
    let still = MobRender {
        id: u32::MAX,
        kind: player.kind,
        custom_name: None,
        baby: false,
        partial: player.partial,
        age: player.age,
        body_yaw: player.body_yaw,
        head_yaw: 0.0,
        pitch: 0.0,
        walk_position: 0.0,
        walk_speed: 0.0,
        hurt_time: player.hurt_time,
        death_time: 0,
        on_ground: true,
    };
    let size = measure(&doll.look);
    let s = back_scale(size, many);
    let share = CASE_SIZE;
    // Two dolls stand side by side in the one case.
    let side = if many > 1 { (i as f32 - (many - 1) as f32 / 2.0) * 6.0 * CASE_SIZE / 16.0 } else { 0.0 };
    draw.push();
    // `AvatarRenderer.scale`: a player's model is drawn a little smaller than life.
    draw.scale([0.9375; 3]);
    if let Some(pose) = body {
        draw.translate([pose.x / 16.0, -pose.y / 16.0, -pose.z / 16.0]);
        // The body turns about its own top, 24 pixels up.
        turn(draw, NO_TURN, [pose.x_rot.to_degrees(), pose.y_rot.to_degrees(), pose.z_rot.to_degrees()]);
    }
    // Beside a backpack: to her own side, made smaller about the middle of the back.
    if let Some((across, size)) = shift {
        let middle = [0.0, 18.0 / 16.0, -2.0 / 16.0];
        draw.translate([across + middle[0], middle[1], middle[2]]);
        draw.scale([size; 3]);
        draw.translate([-middle[0], -middle[1], -middle[2]]);
    }
    // Her case on the back, and she in it, looking out of its glass.
    // One case, whoever rides in it: drawn with the first.
    if i == 0 {
        draw_case(draw, 0.0, share);
    }
    let inside = -2.0 + (CASE_INSIDE - CASE_MID[0]) * share;
    draw.translate([side, 18.0 / 16.0 - size.top * s / 2.0, inside / 16.0 + (size.back.min(BACK_DEPTH) * s) / 2.0]);
    draw.rotate_about([0.0, 1.0, 0.0], 180.0, NO_TURN);
    draw.scale([s; 3]);
    match doll.look {
        Look::Base => draw_doll(host, &still, draw, doll.sprite, doll.held),
        Look::Boxes(model) => draw_model(host, &still, draw, doll.sprite, doll.held, model),
    };
    draw.pop();
}

fn draw_box_on(
    draw: &mut dyn BlockEntityDrawContext,
    sprite: &str,
    b: &ModelBox,
    tex: [f32; 2],
    tint: u32,
) -> bool {
    let mut drawn = false;
    for face in faces_on(b, tex) {
        drawn |= draw.quad(sprite, face.corners, face.uv, tint);
    }
    drawn
}

/// How big a doll's arms are drawn in first person: her 8-pixel arm as long as a player's.
const FIRST_PERSON_ARM: f32 = 1.5;

/// A driven doll's two arms in first person, seen from her eyes: from the bottom corners of the
/// view, reaching forward. The right one swings as she mines and builds. False when nothing drew.
pub fn draw_first_person_arms(draw: &mut dyn BlockEntityDrawContext, sprite: &str, model: &Model, swing: f32, equip: f32) -> bool {
    let mut drawn = false;
    for (role, side) in [(RightArm, 1.0f32), (LeftArm, -1.0f32)] {
        let Some(arm) = model.parts.iter().find(|p| p.role == role && !p.child) else { continue };
        let lift = if side > 0.0 { (swing * std::f32::consts::PI).sin() } else { 0.0 };
        draw.push();
        draw.translate([side * 0.4, -0.6 - equip * 0.6 + lift * 0.12, -0.3 - lift * 0.25]);
        draw.rotate_about([0.0, 1.0, 0.0], side * 12.0, [0.0; 3]);
        draw.rotate_about([1.0, 0.0, 0.0], 110.0 - lift * 30.0, [0.0; 3]);
        draw.scale([FIRST_PERSON_ARM; 3]);
        // The shoulder at the origin, across the arm's middle.
        let o = arm.b.pivot;
        let mid = arm.b.offset[0] + arm.b.size[0] / 2.0;
        let moved = |b: &ModelBox| ModelBox { pivot: [b.pivot[0] - o[0] - mid, 24.0 + b.pivot[1] - o[1], b.pivot[2] - o[2]], ..*b };
        drawn |= draw_box_on(draw, sprite, &moved(&arm.b), model.tex, 0xFF_FF_FF);
        for child in model.parts.iter().filter(|c| c.child && c.role == role) {
            let b = moved(&child.b);
            draw.push();
            turn(draw, b.pivot, child.rot);
            draw_box_on(draw, sprite, &b, model.tex, 0xFF_FF_FF);
            draw.pop();
        }
        draw.pop();
    }
    drawn
}

/// Draws one of the extra dolls for one frame: false when its texture is missing.
pub fn draw_model(
    host: &dyn Host,
    mob: &MobRender<'_>,
    draw: &mut dyn BlockEntityDrawContext,
    sprite: &str,
    held: &str,
    model: &Model,
) -> bool {
    let tint = if mob.hurt_time > 0 || mob.death_time > 0 {
        0xFF_80_80
    } else {
        0xFF_FF_FF
    };
    let pi = std::f32::consts::PI;
    let phase = mob.walk_position * 0.6662;
    let leg = (phase.cos() * model.leg_angle * mob.walk_speed).to_degrees();
    let swing = super::swing_of(mob.id);
    let mut arm = (phase + pi).cos() * mob.walk_speed;
    if swing > 0.0 {
        let eased = 1.0 - (1.0 - swing).powi(4);
        arm -= (eased * pi).sin() * 1.2 + (swing * pi).sin() * 0.525;
    }
    let left_arm = (phase + pi).cos() * mob.walk_speed;
    let pull = super::pull_shown(mob.id);
    let pose = |role: Role| -> [f32; 3] {
        match role {
            Head | Headwear => [mob.pitch, mob.head_yaw, 0.0],
            Body => NO_TURN,
            // `ArmPose.BOW_AND_ARROW`.
            RightArm if pull.is_some() => [mob.pitch - 90.0, mob.head_yaw - 5.7, 0.0],
            LeftArm if pull.is_some() => [mob.pitch - 90.0, mob.head_yaw + 28.6, 0.0],
            RightArm => [arm.to_degrees(), 0.0, 0.0],
            LeftArm => [-left_arm.to_degrees(), 0.0, 0.0],
            RightLeg => [leg, 0.0, 0.0],
            LeftLeg => [-leg, 0.0, 0.0],
        }
    };

    draw.push();
    let scale = drawn_scale(model);
    if scale != 1.0 {
        draw.scale([scale; 3]);
    }
    if mob.death_time > 0 {
        let tipped = ((mob.death_time as f32 + mob.partial - 1.0) / 20.0 * 1.6)
            .sqrt()
            .min(1.0);
        draw.rotate_about([0.0, 0.0, 1.0], tipped * 90.0, [0.0, 0.0, 0.0]);
    }
    let mut drawn = false;
    for part in model.parts.iter().filter(|p| !p.child) {
        draw.push();
        turn(draw, part.b.pivot, pose(part.role));
        drawn |= draw_box_on(draw, sprite, &part.b, model.tex, tint);
        if part.role == Head && super::pacifier_on(mob.id) {
            draw_pacifier(host, draw, &part.b);
        }
        for child in model
            .parts
            .iter()
            .filter(|c| c.child && c.role == part.role)
        {
            draw.push();
            turn(draw, child.b.pivot, child.rot);
            if std::ptr::eq(model, &NITORI) && !mob.on_ground && child.b.tex == PROPELLER {
                let spin = ((mob.age + mob.partial) * 47.0) % 360.0;
                draw.rotate_about([0.0, 1.0, 0.0], spin, to_pose([0.0, child.b.pivot[1] + child.b.offset[1], 0.5]));
            }
            draw_box_on(draw, sprite, &child.b, model.tex, tint);
            draw.pop();
        }
        if part.role == Body && std::ptr::eq(model, &SATORI) {
            draw_satori_eye(draw, tint);
        }
        if part.role == RightArm && !held.is_empty() {
            // The hand: just past the bottom of the arm, in the middle of it.
            let b = part.b;
            let hand = [
                b.pivot[0] + b.offset[0] + b.size[0] / 2.0,
                b.pivot[1] + b.offset[1] + b.size[1] + 1.0,
                b.pivot[2] + b.offset[2] + b.size[2] / 2.0,
            ];
            draw.push();
            draw.translate(to_pose(hand));
            draw.rotate_about([1.0, 0.0, 0.0], 90.0, [0.0, 0.0, 0.0]);
            draw.rotate_about([0.0, 1.0, 0.0], 180.0, [0.0, 0.0, 0.0]);
            let s = model.item_scale;
            draw.scale([s, s, s]);
            draw_drawn(host, draw, held, pull);
            draw.pop();
        }
        draw.pop();
    }
    draw.pop();
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bow_is_drawn_in_three_pictures() {
        assert_eq!([0.0, 0.5, 0.65, 0.89, 0.9, 1.0].map(frame), [0, 0, 1, 1, 2, 2]);
    }

    #[test]
    fn each_extra_model_stands_on_the_ground_and_hangs_things_only_from_parts_it_has() {
        for (model, tall) in [
            (&MARISA, 22.0),
            (&REIMU, 22.0),
            (&AYA, 22.0),
            (&YUUKA, 24.0),
            (&GOLIATH, 44.0),
        ] {
            let feet = model
                .parts
                .iter()
                .map(|p| p.b.pivot[1] + p.b.offset[1] + p.b.size[1])
                .fold(f32::MIN, f32::max);
            assert_eq!(feet, 24.0, "{model:?}");
            let top = model
                .parts
                .iter()
                .filter(|p| p.role == Head && !p.child)
                .map(|p| p.b.pivot[1] + p.b.offset[1])
                .fold(f32::MAX, f32::min);
            assert_eq!(24.0 - top, tall);
        }
        for model in [
            &MARISA, &REIMU, &AYA, &WAKASAGI, &YUUKA, &GOLIATH, &YUKARI, &PATCHOULI, &ALICE, &JOON, &SATORI,
        ] {
            for child in model.parts.iter().filter(|p| p.child) {
                assert!(
                    model.parts.iter().any(|p| !p.child && p.role == child.role),
                    "{child:?}"
                );
            }
        }
    }

    #[test]
    fn a_doll_on_a_back_fits_it_and_a_small_one_keeps_its_size() {
        let base = measure(&Look::Base);
        // Her head is 14 pixels up, her ribbon a little over it.
        assert!((14.0 / 16.0..1.05).contains(&base.head), "{base:?}");
        assert!(base.top * back_scale(base, 1) <= BACK_FIT + 1e-4, "{base:?}");
        for model in [&MARISA, &AYA, &GOLIATH, &YUKARI, &EIRIN, &NITORI] {
            let size = measure(&Look::Boxes(model));
            assert!(size.top >= size.head && size.head > 0.8, "{size:?}");
            assert!(size.top * back_scale(size, 1) <= BACK_FIT + 1e-4, "{size:?}");
            assert!(back_scale(size, 2) < back_scale(size, 1));
        }
        // Goliath's head is 44 pixels up.
        assert!(measure(&Look::Boxes(&GOLIATH)).head >= 44.0 / 16.0);
    }

    #[test]
    fn the_case_rides_behind_the_back_with_its_glass_outermost() {
        for (side, share) in [(0.0, 1.0), (0.0, CASE_SIZE)] {
            let boxes: Vec<_> = CASE
                .iter()
                .filter(|(_, t, _)| !is_strap(*t))
                .map(|(f, t, g)| (case_box(*f, *t, side, share), *g))
                .chain(straps().into_iter().map(|ab| (ab, false)))
                .collect();
            assert!(boxes.iter().all(|((a, b), _)| a[2] < b[2] && a[0] < b[0] && a[1] < b[1]));
            // The case itself behind the back; only the straps come forward.
            let case = boxes.iter().filter(|((a, _), _)| a[2] < -2.0 - 1e-4);
            assert!(case.clone().count() >= 6 && case.clone().all(|((_, b), _)| b[2] <= -2.0 + 1e-4 || b[2] - (-2.0) <= 9.0 * share + 1e-4));
            // Nothing of it goes into the body (8 wide, 4 deep, from 12 to 24 up).
            assert!(boxes.iter().all(|((a, b), _)| a[0] >= 4.0 - 1e-4 || b[0] <= -4.0 + 1e-4 || a[1] >= 24.0 - 1e-4 || b[1] <= 12.0 + 1e-4 || a[2] >= 2.0 - 1e-4 || b[2] <= -2.0 + 1e-4), "{boxes:?}");
            let outer = boxes.iter().map(|((a, _), _)| a[2]).fold(f32::MAX, f32::min);
            assert!(boxes.iter().filter(|(_, g)| *g).all(|((a, _), _)| a[2] == outer));
            // The doll's room, between the glass and the inner wall, is about a block high.
            let glass = boxes.iter().find(|(_, g)| *g).unwrap().0;
            assert!((glass.1[1] - glass.0[1] - 18.0 * share).abs() < 1e-4);
        }
    }

    #[test]
    fn the_new_dolls_stand_on_the_ground() {
        for model in [&YUKARI, &PATCHOULI, &ALICE, &JOON] {
            let feet = model
                .parts
                .iter()
                .map(|p| p.b.pivot[1] + p.b.offset[1] + p.b.size[1])
                .fold(f32::MIN, f32::max);
            assert_eq!(feet, 24.0, "{model:?}");
        }
    }

    #[test]
    fn goliaths_texture_is_unwrapped_at_its_own_size() {
        // The head's front: pixels (8, 8) to (16, 16) of 128x128.
        assert_eq!(
            faces_on(&GOLIATH.parts[0].b, GOLIATH.tex)[0].uv,
            [1.0, 1.0, 2.0, 2.0]
        );
    }

    #[test]
    fn the_feet_are_on_the_ground_and_the_doll_is_14_pixels_tall() {
        assert_eq!(to_pose([0.0, 24.0, 0.0]), [0.0, 0.0, 0.0]);
        let top = faces(&HEAD)[0].corners[0][1];
        assert_eq!(top, 14.0 / 16.0);
    }

    #[test]
    fn the_heads_front_is_where_vanilla_unwraps_it() {
        // A 4x4x4 box at (0, 0): the front is pixels (4, 4) to (8, 8) of a 64x32 texture.
        assert_eq!(faces(&HEAD)[0].uv, [1.0, 2.0, 2.0, 4.0]);
    }

    #[test]
    fn the_front_faces_forward_and_the_left_arm_is_on_the_left() {
        let front = faces(&HEAD)[0].corners;
        assert!(front.iter().all(|c| c[2] > 0.0));
        let arm = faces(&LEFT_ARM)[0].corners;
        assert!(arm.iter().all(|c| c[0] >= 2.0 / 16.0));
    }

    #[test]
    fn every_face_winds_outward() {
        for b in [
            HEAD, BODY, RIGHT_ARM, LEFT_ARM, RIGHT_LEG, LEFT_LEG, SKIRT_1, SKIRT_2, RIBBON,
        ] {
            let centre = {
                let f = faces(&b);
                let (a, c) = (f[0].corners[0], f[1].corners[1]);
                [
                    (a[0] + c[0]) / 2.0,
                    (a[1] + c[1]) / 2.0,
                    (a[2] + c[2]) / 2.0,
                ]
            };
            for face in faces(&b) {
                let [tl, bl, _, tr] = face.corners;
                let e1 = [bl[0] - tl[0], bl[1] - tl[1], bl[2] - tl[2]];
                let e2 = [tr[0] - tl[0], tr[1] - tl[1], tr[2] - tl[2]];
                let n = [
                    e1[1] * e2[2] - e1[2] * e2[1],
                    e1[2] * e2[0] - e1[0] * e2[2],
                    e1[0] * e2[1] - e1[1] * e2[0],
                ];
                let out = [tl[0] - centre[0], tl[1] - centre[1], tl[2] - centre[2]];
                assert!(
                    n[0] * out[0] + n[1] * out[1] + n[2] * out[2] > 0.0,
                    "{face:?}"
                );
            }
        }
    }
}

/// Eirin: her nurse's cap with its cross, and her long braid down her back. The braid and the cross
/// are the head's, so they turn with it.
pub static EIRIN: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        bx(Head, false, [0.0, 0.0], [-3.0, -6.0, -3.0], [6.0, 6.0, 6.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Body, false, [0.0, 12.0], [-3.0, 0.0, -1.5], [6.0, 7.0, 3.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Body, true, [0.0, 24.0], [-3.0, 1.5, -1.0], [6.0, 3.0, 2.0], 0.0, [0.0, 8.0, 0.0], [-20.0, 0.0, 0.0]),
        bx(Body, true, [0.0, 29.0], [-3.0, 0.0, -2.0], [6.0, 1.0, 4.0], 0.0, [0.0, 14.0, 0.0], NO_TURN),
        bx(Body, true, [0.0, 34.0], [-4.0, 0.0, -3.0], [8.0, 2.0, 6.0], 0.0, [0.0, 15.0, 0.0], NO_TURN),
        bx(Body, true, [0.0, 42.0], [-5.0, 0.0, -4.0], [10.0, 3.0, 8.0], 0.0, [0.0, 17.0, 0.0], NO_TURN),
        bx(RightArm, false, [30.0, 12.0], [-2.0, -1.0, -1.0], [2.0, 7.0, 2.0], 0.0, [-3.0, 9.0, 0.0], NO_TURN),
        bx(LeftArm, false, [38.0, 37.0], [0.0, -1.0, -1.0], [2.0, 7.0, 2.0], 0.0, [3.0, 9.0, 0.0], NO_TURN),
        bx(RightLeg, false, [18.0, 12.0], [-3.0, 0.0, -1.5], [3.0, 8.0, 3.0], 0.0, [0.0, 16.0, 0.0], NO_TURN),
        bx(LeftLeg, false, [18.0, 12.0], [0.0, 0.0, -1.5], [3.0, 8.0, 3.0], 0.0, [0.0, 16.0, 0.0], NO_TURN),
        bx(Headwear, false, [24.0, 0.0], [-3.0, -6.0, -3.0], [6.0, 6.0, 6.0], 0.375, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [1.0, -1.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [-3.0, -1.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [-1.0, -1.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [1.0, 1.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [-3.0, 1.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [-1.0, 3.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [-1.0, 5.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [-1.0, 7.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [-1.0, 1.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [0.0, 3.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [17.0, 8.0], [-2.0, 3.0, 3.42], [2.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 29.0], [-0.5, -6.0, -3.58], [1.0, 2.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 29.0], [-1.0, -5.5, -3.58], [2.0, 1.0, 0.0], 0.0, [0.0, 8.0, 0.0], NO_TURN),
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 1.0,
};

/// Nitori (mxpbxb's model): her twin tails, hair clips and the key on top part of her head, her
/// cap on her hat layer, her backpack on her back. A tenth smaller than the others.
/// Her propeller blade's texture corner: it spins while she is off the ground.
const PROPELLER: [f32; 2] = [22.0, 35.0];

pub static NITORI: Model = Model {
    tex: [64.0, 64.0],
    parts: &[
        bx(Head, false, [0.0, 0.0], [-3.0, -6.0, -3.0], [6.0, 6.0, 6.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Body, false, [0.0, 12.0], [-3.0, 0.0, -1.5], [6.0, 8.0, 3.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(RightArm, false, [30.0, 12.0], [-2.0, -1.0, -1.0], [2.0, 8.0, 2.0], 0.0, [-3.0, 7.0, 0.0], NO_TURN),
        bx(RightLeg, false, [30.0, 45.0], [-3.0, 0.0, -1.5], [3.0, 9.0, 3.0], 0.0, [0.0, 15.0, 0.0], NO_TURN),
        bx(LeftLeg, false, [29.0, 45.0], [0.0, 0.0, -1.5], [3.0, 9.0, 3.0], 0.0, [0.0, 15.0, 0.0], NO_TURN),
        bx(Headwear, false, [24.0, 0.0], [-3.0, -6.0, -3.0], [6.0, 6.0, 6.0], 0.38, [0.0, 6.0, 0.0], NO_TURN),
        bx(LeftArm, false, [30.0, 12.0], [0.0, -1.0, -1.0], [2.0, 8.0, 2.0], 0.0, [3.0, 7.0, 0.0], NO_TURN),
        bx(Body, true, [0.0, 24.0], [-3.0, 1.5, -1.0], [6.0, 4.0, 2.0], 0.0, [0.0, 5.0, 0.0], [-20.0, 0.0, 0.0]),
        bx(Body, true, [0.0, 30.0], [-3.0, 7.0, -2.0], [6.0, 1.0, 4.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Body, true, [0.0, 35.0], [-4.0, 8.0, -3.0], [8.0, 2.0, 6.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Body, true, [0.0, 43.0], [-5.0, 10.0, -4.5], [10.0, 2.0, 9.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [-5.0, -6.0, -1.0], [2.0, 1.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [-6.0, -3.0, -1.0], [1.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [-6.0, -6.0, -1.0], [2.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [-7.0, -6.0, -1.0], [1.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [-6.0, -5.0, -1.0], [2.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [-7.0, -5.0, -1.0], [1.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [-6.0, -6.0, -2.0], [1.0, 3.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [-6.0, -6.0, 0.0], [1.0, 3.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [2.0, -6.0, -1.0], [2.0, 1.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [5.0, -6.0, -1.0], [2.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [42.0, 1.0], [5.0, -5.0, -1.0], [2.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [5.0, -6.0, -2.0], [1.0, 3.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [5.0, -6.0, 0.0], [1.0, 3.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [4.0, -6.0, -1.0], [1.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [4.0, -5.0, -1.0], [1.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Headwear, true, [39.0, 17.0], [-3.0, -7.0, -3.0], [6.0, 1.0, 6.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Headwear, true, [41.0, 16.0], [-3.0, -8.0, -2.0], [6.0, 1.0, 5.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [43.0, 1.0], [5.0, -3.0, -1.0], [1.0, 2.0, 2.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Body, true, [43.0, 15.0], [-2.0, 1.0, 1.0], [4.0, 5.0, 3.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [59.0, 34.0], [-4.0, -7.0, -1.0], [1.0, 2.0, 1.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [59.0, 34.0], [3.0, -7.0, -1.0], [1.0, 2.0, 1.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [29.0, 34.0], [-0.5, -11.0, 0.0], [1.0, 3.0, 1.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [22.0, 35.0], [-3.5, -11.0, 0.0], [7.0, 0.0, 1.0], 0.0, [0.0, 6.0, 0.0], NO_TURN),
        bx(Head, true, [23.0, 36.0], [-3.0, -3.0, -1.0], [7.0, 0.0, 1.0], 0.0, [-0.5, -2.0, 0.0], [0.0, -90.0, 0.0]),
    ],
    leg_angle: 1.4,
    item_scale: 0.8,
    scale: 0.9,
};
