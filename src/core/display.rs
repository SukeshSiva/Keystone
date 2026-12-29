use crate::config::{AppConfig, DisplayPreset, SavedMonitorProfile};
use std::collections::{HashMap, HashSet};
use windows_sys::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, SetDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ALL_PATHS, QDC_ONLY_ACTIVE_PATHS, SDC_ALLOW_CHANGES,
    SDC_ALLOW_PATH_ORDER_CHANGES, SDC_APPLY, SDC_SAVE_TO_DATABASE, SDC_TOPOLOGY_SUPPLIED,
    SDC_USE_SUPPLIED_DISPLAY_CONFIG,
};
use windows_sys::Win32::Foundation::{LUID, POINT};

const DISPLAYCONFIG_PATH_ACTIVE: u32 = 0x0000_0001;
const DISPLAYCONFIG_PATH_MODE_IDX_INVALID: u32 = 0xFFFF_FFFF;

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub stable_id: String,
    pub friendly_name: String,
    pub hardware_name: String,
    pub connection_type: String,
    pub is_connected: bool,
    pub is_active: bool,
    pub is_primary: bool,
    pub width: i32,
    pub height: i32,
    pub pos_x: i32,
    pub pos_y: i32,
    pub refresh_hz: f64,
}

impl MonitorInfo {
    pub fn summary(&self) -> String {
        let mut meta = Vec::new();
        if !self.connection_type.is_empty() {
            meta.push(self.connection_type.clone());
        }
        if self.is_active && self.width > 0 && self.height > 0 {
            if self.refresh_hz > 1.0 {
                meta.push(format!(
                    "{}×{} @ {:.0}Hz",
                    self.width, self.height, self.refresh_hz
                ));
            } else {
                meta.push(format!("{}×{}", self.width, self.height));
            }
        } else if !self.is_connected && self.width > 0 && self.height > 0 {
            meta.push(format!("{}×{} last", self.width, self.height));
        }
        if self.is_active && self.is_primary {
            meta.push("Primary".to_string());
        }
        let state = if !self.is_connected {
            "Offline"
        } else if self.is_active {
            "ON"
        } else {
            "OFF"
        };
        meta.push(state.to_string());
        format!("{}  ({})", self.friendly_name, meta.join(" · "))
    }

    /// Connection and mode, for next to the name and state.
    pub fn details(&self) -> String {
        let mut parts = Vec::new();
        if !self.connection_type.is_empty() {
            parts.push(self.connection_type.clone());
        }
        if self.width > 0 && self.height > 0 {
            parts.push(format!("{}×{}", self.width, self.height));
        }
        if self.refresh_hz > 1.0 {
            parts.push(format!("{:.0} Hz", self.refresh_hz));
        }
        parts.join(" · ")
    }
}

#[derive(Debug, Clone)]
pub struct DisplayResult {
    pub ok: bool,
    pub message: String,
}

impl DisplayResult {
    fn ok(msg: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: msg.into(),
        }
    }
    fn fail(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: msg.into(),
        }
    }
}

fn luid_key(l: LUID) -> u64 {
    ((l.HighPart as u32 as u64) << 32) | (l.LowPart as u64)
}

fn target_key(l: LUID, target_id: u32) -> (u64, u32) {
    (luid_key(l), target_id)
}

fn query_config(
    flags: u32,
) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>)> {
    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) != 0 {
            return None;
        }
        let mut paths = vec![std::mem::zeroed::<DISPLAYCONFIG_PATH_INFO>(); path_count as usize];
        let mut modes = vec![std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>(); mode_count as usize];
        let rc = QueryDisplayConfig(
            flags,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            std::ptr::null_mut(),
        );
        if rc != 0 {
            return None;
        }
        paths.truncate(path_count as usize);
        modes.truncate(mode_count as usize);
        Some((paths, modes))
    }
}

fn query_target_name(adapter: LUID, target_id: u32) -> DISPLAYCONFIG_TARGET_DEVICE_NAME {
    unsafe {
        let mut req: DISPLAYCONFIG_TARGET_DEVICE_NAME = std::mem::zeroed();
        req.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: adapter,
            id: target_id,
        };
        let _ = DisplayConfigGetDeviceInfo(&mut req.header);
        req
    }
}

fn query_source_gdi_name(adapter: LUID, source_id: u32) -> String {
    let mut req: DISPLAYCONFIG_SOURCE_DEVICE_NAME = unsafe { std::mem::zeroed() };
    req.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
        adapterId: adapter,
        id: source_id,
    };
    if unsafe { DisplayConfigGetDeviceInfo(&mut req.header) } == 0 {
        utf16_cstr(&req.viewGdiDeviceName)
    } else {
        String::new()
    }
}

fn utf16_cstr(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end]).trim().to_string()
}

fn format_tech(tech: i32) -> String {
    match tech {
        0 => "VGA",
        1 => "S-Video",
        2 => "Composite",
        3 => "Component",
        4 => "DVI",
        5 => "HDMI",
        6 => "LVDS",
        10 => "DisplayPort",
        11 => "DP Embedded",
        15 => "Miracast",
        -2147483648 => "Internal",
        _ => "Display",
    }
    .to_string()
}

fn build_friendly_name(
    tn: &DISPLAYCONFIG_TARGET_DEVICE_NAME,
    tech: &str,
    target_id: u32,
) -> String {
    let name = utf16_cstr(&tn.monitorFriendlyDeviceName);
    if !name.is_empty() {
        name
    } else {
        format!("{tech} {target_id}")
    }
}

fn build_stable_id(
    tn: &DISPLAYCONFIG_TARGET_DEVICE_NAME,
    target_id: u32,
    friendly: &str,
) -> String {
    let dev_path = utf16_cstr(&tn.monitorDevicePath);
    if !dev_path.is_empty() {
        dev_path
    } else if tn.edidManufactureId != 0 || tn.edidProductCodeId != 0 {
        format!(
            "EDID_{:04X}_{:04X}_{}",
            tn.edidManufactureId, tn.edidProductCodeId, tn.connectorInstance
        )
    } else {
        format!("TGT_{target_id}_{friendly}")
    }
}

fn read_source_geometry(mode: &DISPLAYCONFIG_MODE_INFO) -> (i32, i32, i32, i32) {
    unsafe {
        let s = mode.Anonymous.sourceMode;
        (s.width as i32, s.height as i32, s.position.x, s.position.y)
    }
}

fn write_source_position(mode: &mut DISPLAYCONFIG_MODE_INFO, x: i32, y: i32) {
    mode.Anonymous.sourceMode.position.x = x;
    mode.Anonymous.sourceMode.position.y = y;
}

/// A monitor that is on, with what the color page needs to address it.
pub struct ActiveOutput {
    pub stable_id: String,
    pub hardware_name: String,
    pub gdi_name: String,
    pub adapter: LUID,
    pub source_id: u32,
    pub origin: POINT,
    pub hdr: bool,
    /// Bits per color that Windows sends, if it says.
    pub bits: Option<u32>,
}

pub fn active_outputs() -> Vec<ActiveOutput> {
    let (paths, modes) = query_config(QDC_ONLY_ACTIVE_PATHS).unwrap_or_default();
    paths
        .iter()
        .map(|p| {
            let (adapter, target) = (p.targetInfo.adapterId, p.targetInfo.id);
            let tn = query_target_name(adapter, target);
            let tech = format_tech(p.targetInfo.outputTechnology);
            let hardware_name = build_friendly_name(&tn, &tech, target);
            let (hdr, bits) = color_info(adapter, target);
            ActiveOutput {
                stable_id: build_stable_id(&tn, target, &hardware_name),
                hardware_name,
                gdi_name: query_source_gdi_name(p.sourceInfo.adapterId, p.sourceInfo.id),
                adapter: p.sourceInfo.adapterId,
                source_id: p.sourceInfo.id,
                origin: path_origin(p, &modes).unwrap_or(POINT { x: 0, y: 0 }),
                hdr,
                bits,
            }
        })
        .collect()
}

fn path_origin(p: &DISPLAYCONFIG_PATH_INFO, modes: &[DISPLAYCONFIG_MODE_INFO]) -> Option<POINT> {
    let i = unsafe { p.sourceInfo.Anonymous.modeInfoIdx };
    let m = modes
        .get(i as usize)
        .filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE)?;
    let (_, _, x, y) = read_source_geometry(m);
    Some(POINT { x, y })
}

/// The top left corner of a screen on the desktop right now.
pub fn source_origin(adapter: LUID, source_id: u32) -> Option<POINT> {
    let (paths, modes) = query_config(QDC_ONLY_ACTIVE_PATHS)?;
    let p = paths.iter().find(|p| {
        p.sourceInfo.id == source_id && luid_key(p.sourceInfo.adapterId) == luid_key(adapter)
    })?;
    path_origin(p, &modes)
}

fn color_info(adapter: LUID, target_id: u32) -> (bool, Option<u32>) {
    unsafe {
        let mut req: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO = std::mem::zeroed();
        req.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size: std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
            adapterId: adapter,
            id: target_id,
        };
        // Bit 1: advanced color is on. Bit 2: only for wide color, which isn't HDR.
        if DisplayConfigGetDeviceInfo(&mut req.header) != 0 {
            return (false, None);
        }
        let bits = Some(req.bitsPerColorChannel).filter(|b| (6..=16).contains(b));
        (req.Anonymous.value & 6 == 2, bits)
    }
}

pub fn get_monitors(cfg: &mut AppConfig, update_profiles: bool) -> Vec<MonitorInfo> {
    let Some((all_paths, _)) = query_config(QDC_ALL_PATHS) else {
        return Vec::new();
    };
    let (active_paths, active_modes) = query_config(QDC_ONLY_ACTIVE_PATHS).unwrap_or_default();

    let mut active_by_target: HashMap<(u64, u32), DISPLAYCONFIG_PATH_INFO> = HashMap::new();
    for p in &active_paths {
        active_by_target
            .entry(target_key(p.targetInfo.adapterId, p.targetInfo.id))
            .or_insert(*p);
    }

    struct Resolved {
        path: DISPLAYCONFIG_PATH_INFO,
        stable_id: String,
        hw_name: String,
        tech: String,
        is_active: bool,
        is_available: bool,
    }

    let mut unique: HashMap<(u64, u32), Resolved> = HashMap::new();
    for p in &all_paths {
        let is_avail = p.targetInfo.targetAvailable != 0;
        let tk = target_key(p.targetInfo.adapterId, p.targetInfo.id);
        let is_active = active_by_target.contains_key(&tk);
        if !is_avail && !is_active {
            continue;
        }
        if let Some(ex) = unique.get_mut(&tk) {
            if is_active && !ex.is_active {
                ex.path = active_by_target[&tk];
                ex.is_active = true;
                ex.is_available = is_avail;
            }
            continue;
        }
        let chosen = if is_active { active_by_target[&tk] } else { *p };
        let tn = query_target_name(chosen.targetInfo.adapterId, chosen.targetInfo.id);
        let tech = format_tech(chosen.targetInfo.outputTechnology);
        let hw_name = build_friendly_name(&tn, &tech, chosen.targetInfo.id);
        let stable_id = build_stable_id(&tn, chosen.targetInfo.id, &hw_name);
        unique.insert(
            tk,
            Resolved {
                path: chosen,
                stable_id,
                hw_name,
                tech,
                is_active,
                is_available: is_avail,
            },
        );
    }

    let mut result = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut changed = false;

    for r in unique.values() {
        let friendly = cfg.get_display_label(&r.stable_id, &r.hw_name);
        let mut mi = MonitorInfo {
            stable_id: r.stable_id.clone(),
            friendly_name: friendly,
            hardware_name: r.hw_name.clone(),
            connection_type: r.tech.clone(),
            is_connected: r.is_available || r.is_active,
            is_active: r.is_active,
            is_primary: false,
            width: 0,
            height: 0,
            pos_x: 0,
            pos_y: 0,
            refresh_hz: 0.0,
        };

        if r.is_active {
            if r.path.targetInfo.refreshRate.Denominator > 0 {
                mi.refresh_hz = r.path.targetInfo.refreshRate.Numerator as f64
                    / r.path.targetInfo.refreshRate.Denominator as f64;
            }
            let src_idx = unsafe { r.path.sourceInfo.Anonymous.modeInfoIdx };
            if src_idx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID {
                if let Some(m) = active_modes.get(src_idx as usize) {
                    if m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                        let (w, h, px, py) = read_source_geometry(m);
                        mi.width = w;
                        mi.height = h;
                        mi.pos_x = px;
                        mi.pos_y = py;
                        mi.is_primary = px == 0 && py == 0;
                    }
                }
            }
            if update_profiles {
                changed |= cfg.upsert_profile(SavedMonitorProfile {
                    stable_id: mi.stable_id.clone(),
                    friendly_name: mi.hardware_name.clone(),
                    custom_label: String::new(),
                    connection_type: mi.connection_type.clone(),
                    source_id: r.path.sourceInfo.id,
                    width: mi.width,
                    height: mi.height,
                    pos_x: mi.pos_x,
                    pos_y: mi.pos_y,
                    was_primary: mi.is_primary,
                    rotation: r.path.targetInfo.rotation as u32,
                    scaling: r.path.targetInfo.scaling as u32,
                    refresh_num: r.path.targetInfo.refreshRate.Numerator,
                    refresh_den: r.path.targetInfo.refreshRate.Denominator,
                    scan_line_ordering: r.path.targetInfo.scanLineOrdering as u32,
                    ..Default::default()
                });
            }
        } else if let Some(saved) = cfg.find_profile(&r.stable_id) {
            mi.width = saved.width;
            mi.height = saved.height;
            mi.pos_x = saved.pos_x;
            mi.pos_y = saved.pos_y;
        }

        seen_ids.insert(mi.stable_id.to_lowercase());
        result.push(mi);
    }

    // Include offline previously-seen monitors
    for sp in &cfg.saved_monitors {
        if sp.stable_id.is_empty() || seen_ids.contains(&sp.stable_id.to_lowercase()) {
            continue;
        }
        let hw = if sp.friendly_name.is_empty() {
            "Saved Display".to_string()
        } else {
            sp.friendly_name.clone()
        };
        let label = if !sp.custom_label.is_empty() {
            sp.custom_label.clone()
        } else {
            hw.clone()
        };
        result.push(MonitorInfo {
            stable_id: sp.stable_id.clone(),
            friendly_name: label,
            hardware_name: hw,
            connection_type: sp.connection_type.clone(),
            is_connected: false,
            is_active: false,
            is_primary: false,
            width: sp.width,
            height: sp.height,
            pos_x: sp.pos_x,
            pos_y: sp.pos_y,
            refresh_hz: 0.0,
        });
    }

    result.sort_by(|a, b| {
        b.is_connected
            .cmp(&a.is_connected)
            .then_with(|| b.is_active.cmp(&a.is_active))
            .then_with(|| b.is_primary.cmp(&a.is_primary))
            .then_with(|| {
                a.friendly_name
                    .to_lowercase()
                    .cmp(&b.friendly_name.to_lowercase())
            })
    });

    if changed {
        let _ = cfg.save();
    }
    result
}

pub fn build_preset_summary(cfg: &AppConfig, preset: &DisplayPreset) -> String {
    if preset.monitors.is_empty() {
        return "No displays configured".to_string();
    }
    let mut on_names = Vec::new();
    let mut off_names = Vec::new();
    for m in &preset.monitors {
        let mut label = cfg.get_display_label(&m.stable_id, &m.stable_id);
        if m.enabled {
            if !preset.primary_stable_id.is_empty()
                && preset.primary_stable_id.eq_ignore_ascii_case(&m.stable_id)
            {
                label.push('*');
            }
            on_names.push(label);
        } else {
            off_names.push(label);
        }
    }
    let mut parts = Vec::new();
    if !on_names.is_empty() {
        parts.push(format!("On: {}", on_names.join(", ")));
    }
    if !off_names.is_empty() {
        parts.push(format!("Off: {}", off_names.join(", ")));
    }
    if preset.disable_unlisted {
        parts.push("All others off".to_string());
    }
    parts.join(" · ")
}

pub fn capture_preset_from_current(cfg: &mut AppConfig, name: &str) -> DisplayPreset {
    let mons = get_monitors(cfg, true);
    let mut preset = DisplayPreset {
        name: if name.trim().is_empty() {
            format!("Preset {}", cfg.presets.len() + 1)
        } else {
            name.trim().to_string()
        },
        include_in_cycle: true,
        ..Default::default()
    };
    for m in &mons {
        let on = m.is_connected && m.is_active;
        preset.set_monitor_state(&m.stable_id, on);
        if on && m.is_primary && preset.primary_stable_id.is_empty() {
            preset.primary_stable_id = m.stable_id.clone();
        }
    }
    preset
}

pub fn toggle_monitors(cfg: &mut AppConfig, ids: &[String]) -> DisplayResult {
    if ids.is_empty() {
        return DisplayResult::fail("No monitors selected.");
    }
    let current = get_monitors(cfg, true);
    let set: HashSet<String> = ids.iter().map(|s| s.to_lowercase()).collect();
    let mut connected = Vec::new();
    let mut any_on = false;
    for m in &current {
        if set.contains(&m.stable_id.to_lowercase()) && m.is_connected {
            connected.push(m.stable_id.clone());
            if m.is_active {
                any_on = true;
            }
        }
    }
    if connected.is_empty() {
        return DisplayResult::fail("Selected monitor(s) are offline.");
    }
    set_monitors_enabled(cfg, &connected, !any_on)
}

pub fn set_monitors_enabled(cfg: &mut AppConfig, ids: &[String], enable: bool) -> DisplayResult {
    let target_set: HashSet<String> = ids.iter().map(|s| s.to_lowercase()).collect();
    let mut preset = DisplayPreset {
        name: if enable { "Enable" } else { "Disable" }.to_string(),
        disable_unlisted: false,
        ..Default::default()
    };
    let current = get_monitors(cfg, true);
    for m in &current {
        if target_set.contains(&m.stable_id.to_lowercase()) {
            preset.set_monitor_state(&m.stable_id, enable);
        } else if m.is_connected {
            preset.set_monitor_state(&m.stable_id, m.is_active);
        }
    }
    apply_preset_inner(cfg, &preset, false)
}

pub fn cycle_preset(cfg: &mut AppConfig) -> DisplayResult {
    let cycle: Vec<DisplayPreset> = cfg.cycle_presets().into_iter().cloned().collect();
    if cycle.is_empty() {
        return DisplayResult::fail("No presets to switch between.");
    }
    let mut next_idx = 0;
    if !cfg.last_applied_preset_id.is_empty() {
        if let Some(pos) = cycle
            .iter()
            .position(|p| p.id.eq_ignore_ascii_case(&cfg.last_applied_preset_id))
        {
            next_idx = (pos + 1) % cycle.len();
        }
    }
    apply_preset(cfg, &cycle[next_idx])
}

pub fn apply_preset(cfg: &mut AppConfig, preset: &DisplayPreset) -> DisplayResult {
    apply_preset_inner(cfg, preset, true)
}

fn apply_preset_inner(
    cfg: &mut AppConfig,
    preset: &DisplayPreset,
    save_last: bool,
) -> DisplayResult {
    let _ = get_monitors(cfg, true);
    let Some((active_paths, active_modes)) = query_config(QDC_ONLY_ACTIVE_PATHS) else {
        return DisplayResult::fail("Could not query active displays.");
    };
    let Some((all_paths, _)) = query_config(QDC_ALL_PATHS) else {
        return DisplayResult::fail("Could not query available displays.");
    };

    let mut active_by_id: HashMap<String, DISPLAYCONFIG_PATH_INFO> = HashMap::new();
    let mut runtime_to_id: HashMap<(u64, u32), String> = HashMap::new();
    for p in &active_paths {
        let tn = query_target_name(p.targetInfo.adapterId, p.targetInfo.id);
        let tech = format_tech(p.targetInfo.outputTechnology);
        let friendly = build_friendly_name(&tn, &tech, p.targetInfo.id);
        let sid = build_stable_id(&tn, p.targetInfo.id, &friendly);
        active_by_id.entry(sid.to_lowercase()).or_insert(*p);
        runtime_to_id.insert(
            target_key(p.targetInfo.adapterId, p.targetInfo.id),
            sid.to_lowercase(),
        );
    }

    let mut avail_by_id: HashMap<String, Vec<DISPLAYCONFIG_PATH_INFO>> = HashMap::new();
    for p in &all_paths {
        let tk = target_key(p.targetInfo.adapterId, p.targetInfo.id);
        if p.targetInfo.targetAvailable == 0 && !runtime_to_id.contains_key(&tk) {
            continue;
        }
        let tn = query_target_name(p.targetInfo.adapterId, p.targetInfo.id);
        let tech = format_tech(p.targetInfo.outputTechnology);
        let friendly = build_friendly_name(&tn, &tech, p.targetInfo.id);
        let sid = build_stable_id(&tn, p.targetInfo.id, &friendly).to_lowercase();
        avail_by_id.entry(sid).or_default().push(*p);
    }

    let mut kept_ids = Vec::new();
    let mut enable_ids = Vec::new();
    for sid in avail_by_id.keys() {
        let is_active = active_by_id.contains_key(sid);
        let want_on = match preset.find_monitor_state(sid) {
            Some(st) => st.enabled,
            None => {
                if preset.disable_unlisted {
                    false
                } else {
                    is_active
                }
            }
        };
        if want_on {
            if is_active {
                kept_ids.push(sid.clone());
            } else {
                enable_ids.push(sid.clone());
            }
        }
    }

    if kept_ids.is_empty() && enable_ids.is_empty() {
        return DisplayResult::fail(format!(
            "Refused '{}': would leave zero displays active.",
            preset.name
        ));
    }

    // Compact kept active paths + modes
    let mut out_paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    let mut out_modes: Vec<DISPLAYCONFIG_MODE_INFO> = Vec::new();
    let mut used_sources: HashMap<u64, HashSet<u32>> = HashMap::new();
    let mut src_mode_idx_by_id: HashMap<String, usize> = HashMap::new();

    for sid in &kept_ids {
        let mut p = active_by_id[sid];
        let old_src_idx = unsafe { p.sourceInfo.Anonymous.modeInfoIdx };
        let old_tgt_idx = unsafe { p.targetInfo.Anonymous.modeInfoIdx };
        p.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        p.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        if let Some(m) = active_modes.get(old_src_idx as usize) {
            let new_idx = out_modes.len();
            out_modes.push(*m);
            p.sourceInfo.Anonymous.modeInfoIdx = new_idx as u32;
            src_mode_idx_by_id.insert(sid.clone(), new_idx);
        }
        if let Some(m) = active_modes.get(old_tgt_idx as usize) {
            let new_idx = out_modes.len();
            out_modes.push(*m);
            p.targetInfo.Anonymous.modeInfoIdx = new_idx as u32;
        }
        used_sources
            .entry(luid_key(p.sourceInfo.adapterId))
            .or_default()
            .insert(p.sourceInfo.id);
        out_paths.push(p);
    }

    for sid in &enable_ids {
        let cands = &avail_by_id[sid];
        let akey = luid_key(cands[0].sourceInfo.adapterId);
        let used = used_sources.entry(akey).or_default();
        let Some(chosen) = cands
            .iter()
            .copied()
            .find(|c| !used.contains(&c.sourceInfo.id))
        else {
            return DisplayResult::fail("No free display source available.");
        };
        used.insert(chosen.sourceInfo.id);
        let mut p = chosen;
        p.flags = DISPLAYCONFIG_PATH_ACTIVE;
        p.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        p.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        out_paths.push(p);
    }

    // Shift primary origin to (0,0) if specified
    if !preset.primary_stable_id.is_empty() {
        if let Some(&pidx) = src_mode_idx_by_id.get(&preset.primary_stable_id.to_lowercase()) {
            let (_, _, px, py) = read_source_geometry(&out_modes[pidx]);
            if px != 0 || py != 0 {
                for m in &mut out_modes {
                    if m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                        let (_, _, x, y) = read_source_geometry(m);
                        write_source_position(m, x - px, y - py);
                    }
                }
            }
        }
    }

    let err = unsafe {
        let e1 = SetDisplayConfig(
            out_paths.len() as u32,
            out_paths.as_ptr(),
            out_modes.len() as u32,
            out_modes.as_ptr(),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE,
        );
        if e1 != 0 {
            let mut topo = out_paths.clone();
            for p in &mut topo {
                p.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                p.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
            }
            SetDisplayConfig(
                topo.len() as u32,
                topo.as_ptr(),
                0,
                std::ptr::null(),
                SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES,
            )
        } else {
            0
        }
    };

    if err != 0 {
        return DisplayResult::fail(format!(
            "Could not apply '{}' (Windows error {err}).",
            preset.name
        ));
    }

    if save_last {
        cfg.last_applied_preset_id = preset.id.clone();
        let _ = cfg.save();
    }
    DisplayResult::ok(format!("Applied: {}", preset.name))
}
