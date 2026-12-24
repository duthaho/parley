use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowMode {
    MacosFloating,
    WindowsTopmost,
    X11Above,
    WaylandNormal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinuxPlan {
    Native(WindowMode),
    ViaXwayland,
}

#[derive(Debug, Default)]
pub struct LinuxEnv<'a> {
    pub session_type: Option<&'a str>,
    pub wayland_display: Option<&'a str>,
    pub display: Option<&'a str>,
    pub force_native_wayland: bool,
}

fn present(v: Option<&str>) -> bool {
    v.is_some_and(|s| !s.is_empty())
}

pub fn plan_linux(env: &LinuxEnv) -> LinuxPlan {
    let on_wayland =
        present(env.wayland_display) || env.session_type.is_some_and(|s| s == "wayland");
    if !on_wayland {
        return LinuxPlan::Native(WindowMode::X11Above);
    }
    if present(env.display) && !env.force_native_wayland {
        return LinuxPlan::ViaXwayland;
    }
    LinuxPlan::Native(WindowMode::WaylandNormal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x11_session_stays_on_top_natively() {
        let env = LinuxEnv {
            session_type: Some("x11"),
            display: Some(":0"),
            ..Default::default()
        };
        assert_eq!(plan_linux(&env), LinuxPlan::Native(WindowMode::X11Above));
    }

    #[test]
    fn wayland_with_xwayland_goes_through_x11() {
        let env = LinuxEnv {
            session_type: Some("wayland"),
            wayland_display: Some("wayland-0"),
            display: Some(":0"),
            ..Default::default()
        };
        assert_eq!(plan_linux(&env), LinuxPlan::ViaXwayland);
    }

    #[test]
    fn wayland_without_xwayland_falls_back_to_normal_window() {
        let env = LinuxEnv {
            session_type: Some("wayland"),
            wayland_display: Some("wayland-0"),
            display: Some(""),
            ..Default::default()
        };
        assert_eq!(
            plan_linux(&env),
            LinuxPlan::Native(WindowMode::WaylandNormal)
        );
    }

    #[test]
    fn user_can_opt_out_of_xwayland() {
        let env = LinuxEnv {
            wayland_display: Some("wayland-0"),
            display: Some(":0"),
            force_native_wayland: true,
            ..Default::default()
        };
        assert_eq!(
            plan_linux(&env),
            LinuxPlan::Native(WindowMode::WaylandNormal)
        );
    }

    #[test]
    fn wayland_detected_from_socket_even_without_session_type() {
        let env = LinuxEnv {
            wayland_display: Some("wayland-1"),
            ..Default::default()
        };
        assert_eq!(
            plan_linux(&env),
            LinuxPlan::Native(WindowMode::WaylandNormal)
        );
    }
}
