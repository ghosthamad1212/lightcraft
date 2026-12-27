//! Film-only mode: the app as a film-negative converter. The library, the negative's conversion,
//! crop and rotation, copy, paste and sync, history and export stay; the digital-photo editing
//! panels and tools (Edit, Profiles, Presets, Remove, Masking, Red Eye, local brushes and
//! gradients), people, map and slideshow leave the tool strip and the menus, and a panel that
//! would show one shows Convert Negative instead. Nothing is removed from the app's code or its
//! commands: the automation interface still reaches all of them, and switching the mode off
//! (View ▸ Film Only, `view.filmOnly`) brings everything back. On by default on macOS.

use crate::state::RightPanel;

/// The right panel's width when film-only mode comes on: room for the film panel's one-line rows.
pub const PANEL_WIDTH: f32 = 330.0;

/// Menu commands film-only mode leaves out, exactly.
const HIDDEN: &[&str] = &[
    "panel.edit",
    "panel.profiles",
    "panel.presets",
    "panel.remove",
    "panel.masking",
    "panel.redeye",
    "panel.map",
    "panel.bursts",
    "develop.auto",
    "develop.treatment",
    "develop.updateProcess",
    "dialog.createPreset",
    "dialog.autoStack",
    "dialog.slideshowExport",
    "dialog.print",
    "faces.detect",
    "file.exportPresets",
    "file.importPresets",
    "photo.showInMap",
    "photo.tagFromTracklog",
    "photo.removeGps",
    "photo.readFocusPoints",
    "view.people",
    "view.soloSections",
    "view.visualizeHdr",
    "view.visualizeSpots",
    "view.softProof",
    "view.slideshow",
    "view.slideshowOptions",
];

/// Menu command families film-only mode leaves out: local brushes and gradients, their mask
/// overlays, the Edit panel's sections, maps, places.
const HIDDEN_PREFIXES: &[&str] = &["tool.", "brush.", "map.", "metadata.", "section.", "view.mask"];

/// Whether film-only mode leaves the menu command `id` out.
pub fn hides_command(id: &str) -> bool {
    HIDDEN.contains(&id) || HIDDEN_PREFIXES.iter().any(|p| id.starts_with(p))
}

/// The right panel film-only mode shows in place of `panel`: Convert Negative for a
/// digital-editing panel, the panel itself otherwise.
pub fn panel_for(panel: RightPanel) -> RightPanel {
    match panel {
        RightPanel::Edit | RightPanel::Profiles | RightPanel::Remove | RightPanel::Masking | RightPanel::RedEye => RightPanel::Negative,
        p => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a film workflow needs stays in the menus; the digital editing tools go.
    #[test]
    fn the_film_workflow_stays_and_digital_editing_goes() {
        for keep in [
            "photo.convertNegative",
            "panel.crop",
            "photo.rotateLeft",
            "develop.copy",
            "develop.paste",
            "develop.matchExposure",
            "develop.reset",
            "dialog.export",
            "file.addFolder",
            "edit.undo",
            "view.theme",
            "view.filmOnly",
        ] {
            assert!(!hides_command(keep), "{keep} is part of the film workflow");
        }
        for go in [
            "panel.edit",
            "panel.masking",
            "tool.brush",
            "tool.radial",
            "brush.larger",
            "map.zoomIn",
            "develop.auto",
            "section.light",
            "view.maskPins",
        ] {
            assert!(hides_command(go), "{go} is digital editing");
        }
        assert_eq!(panel_for(RightPanel::Masking), RightPanel::Negative);
        assert_eq!(panel_for(RightPanel::Crop), RightPanel::Crop);
    }
}
