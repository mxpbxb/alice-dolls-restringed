// Before the mods draw on a player: how the game lays the body over (swimming, gliding, Riptide's
// spin, asleep), which the pose given to mods leaves out.
fn player_lean(mob: &horizon_client::mobs::Mob, partial: f32) {
    use glam::{Mat4, Quat, Vec3};
    use horizon_client::mobs::{anim, render};
    let lean = render::avatar(mob).then(|| {
        let body = anim::body_rot(mob, partial);
        // The same body upright.
        let upright = Mat4::from_scale(Vec3::splat(mob.model_scale()))
            * Mat4::from_rotation_y((180.0 - body).to_radians())
            * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
            * Mat4::from_scale(Vec3::splat(0.9375))
            * Mat4::from_translation(Vec3::new(0.0, -1.501, 0.0));
        let turn = Mat4::from_rotation_y((-body).to_radians());
        let laid = turn.inverse() * render::base_transform_at(mob, partial, Mat4::IDENTITY) * upright.inverse() * turn;
        let (axis, angle) = Quat::from_mat4(&laid).normalize().to_axis_angle();
        let by = laid.w_axis.truncate();
        (by.is_finite() && axis.is_finite() && (angle.abs() > 1.0e-3 || by.length() > 1.0e-3))
            .then(|| (by.to_array(), axis.to_array(), angle.to_degrees()))
    });
    mod_alice_dolls_native::goals::set_player_lean(lean.flatten());
}
