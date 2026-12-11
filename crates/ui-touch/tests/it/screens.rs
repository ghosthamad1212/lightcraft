use lightcraft_engine::Session;
use lightcraft_ui_touch::{Host, Screen};

use crate::{PHONE, Phone, demo_jpegs, disk_session, scratch};

fn middle() -> egui::Pos2 {
    (PHONE / 2.0).to_pos2()
}

/// A cell in the grid's first row (below the top bar).
fn first_cell() -> egui::Pos2 {
    egui::pos2(60.0, 120.0)
}

#[test]
fn an_empty_library_offers_import_and_a_host_without_a_picker_says_so() {
    let mut phone = Phone::new(Session::new());
    assert!(phone.shows("No photos yet"));
    // the Import Photos button, centred 24 points below the middle of the area under the top bar
    let bar = 48.0 + 8.0;
    phone.tap(egui::pos2(PHONE.x / 2.0, bar + (PHONE.y - bar) / 2.0 + 24.0));
    let notice = phone.app.notice().map(str::to_owned);
    assert!(notice.is_some_and(|n| n.contains("no photo picker")), "the reason there is no picker is shown");
}

struct CountingPicker(std::rc::Rc<std::cell::Cell<usize>>);

impl Host for CountingPicker {
    fn pick_photos(&mut self) -> Result<(), String> {
        self.0.set(self.0.get() + 1);
        Ok(())
    }
}

#[test]
fn import_asks_the_host_for_its_picker() {
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut phone = Phone::with_host(Session::new(), Box::new(CountingPicker(asked.clone())));
    // the top bar's Import button
    phone.tap(egui::pos2(PHONE.x - 8.0 - 60.0, 4.0 + 24.0));
    assert_eq!(asked.get(), 1);
    assert!(phone.app.notice().is_none(), "nothing to say when the picker opened");
}

#[test]
fn picked_files_join_the_library_and_fill_the_grid() {
    let files = scratch("picked");
    let paths = demo_jpegs(&files, 4);
    assert_eq!(paths.len(), 4, "demo photos written");
    let lib = scratch("picked-lib");
    let mut phone = Phone::new(disk_session(&lib));
    let ctx = phone.view.ctx.clone();
    phone.app.import_paths(&paths, &ctx);
    // the call returns at once: the files are read on the import's thread, not the UI's
    assert!(phone.app.photos().is_empty());
    assert!(phone.app.importing().is_some());
    phone.settle();
    assert_eq!(phone.app.photos().len(), paths.len());
    assert!(phone.app.notice().is_some_and(|n| n.contains('4')), "{:?}", phone.app.notice());
    assert!(!phone.shows("No photos yet"));
    assert!(phone.app.texture_bytes() > 0, "thumbnails arrived");
}

#[test]
fn an_unreadable_file_is_reported_not_added() {
    let files = scratch("unreadable");
    let bad = files.join("not-a-photo.jpg");
    let _ = std::fs::write(&bad, b"this is text");
    let mut phone = Phone::new(disk_session(&scratch("unreadable-lib")));
    let ctx = phone.view.ctx.clone();
    phone.app.import_paths(&[bad], &ctx);
    phone.settle();
    assert!(phone.app.photos().is_empty());
    assert!(phone.app.notice().is_some(), "the person is told");
}

#[test]
fn tapping_a_cell_opens_that_photo_and_makes_it_active() {
    let mut phone = Phone::new(Session::with_demo());
    phone.settle();
    phone.tap(first_cell());
    assert_eq!(phone.app.screen(), Screen::Viewer(0));
    let first = phone.app.photos()[0];
    assert_eq!(phone.app.session.selection.active, Some(first));
    phone.settle();
    assert!(phone.shows("1 / "));
    // Back
    phone.tap(egui::pos2(40.0, 28.0));
    assert_eq!(phone.app.screen(), Screen::Library);
}

#[test]
fn a_swipe_moves_to_the_neighbour_and_a_short_drag_does_not() {
    let mut phone = Phone::new(Session::with_demo());
    phone.app.open(1);
    phone.settle();
    phone.drag(middle(), egui::vec2(-PHONE.x * 0.5, 0.0));
    assert_eq!(phone.app.screen(), Screen::Viewer(2), "swiped left: the next photo");
    phone.drag(middle(), egui::vec2(PHONE.x * 0.5, 0.0));
    assert_eq!(phone.app.screen(), Screen::Viewer(1), "swiped right: back");
    phone.time += 1.0;
    // slow and short: stays
    phone.frame(vec![
        egui::Event::PointerMoved(middle()),
        egui::Event::PointerButton { pos: middle(), button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
    ]);
    for k in 1..=30 {
        phone.frame(vec![egui::Event::PointerMoved(middle() - egui::vec2(k as f32 * 1.0, 0.0))]);
    }
    phone.frame(vec![egui::Event::PointerButton {
        pos: middle() - egui::vec2(30.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert_eq!(phone.app.screen(), Screen::Viewer(1));
}

#[test]
fn swiping_past_either_end_stays_on_the_end_photo() {
    let mut phone = Phone::new(Session::with_demo());
    phone.app.open(0);
    phone.drag(middle(), egui::vec2(PHONE.x * 0.5, 0.0));
    assert_eq!(phone.app.screen(), Screen::Viewer(0));
    let last = phone.app.photos().len() - 1;
    phone.app.open(last);
    phone.drag(middle(), egui::vec2(-PHONE.x * 0.5, 0.0));
    assert_eq!(phone.app.screen(), Screen::Viewer(last));
}

#[test]
fn zoomed_in_a_drag_pans_instead_of_swiping() {
    let mut phone = Phone::new(Session::with_demo());
    phone.app.open(1);
    phone.settle();
    phone.pinch(middle(), 100.0, 300.0);
    assert!(phone.app.viewer().zoom > 1.0, "the pinch zoomed in");
    phone.drag(middle(), egui::vec2(-PHONE.x * 0.5, 0.0));
    assert_eq!(phone.app.screen(), Screen::Viewer(1), "a zoomed photo pans; it does not change");
}

#[test]
fn a_double_tap_zooms_in_and_another_zooms_back_out() {
    let mut phone = Phone::new(Session::with_demo());
    phone.app.open(1);
    phone.settle();
    phone.double_tap(middle());
    // zoomed: a swipe-length drag pans and stays on the photo
    phone.drag(middle(), egui::vec2(-PHONE.x * 0.5, 0.0));
    assert_eq!(phone.app.screen(), Screen::Viewer(1));
    phone.time += 1.0;
    phone.double_tap(middle());
    phone.time += 1.0;
    phone.drag(middle(), egui::vec2(-PHONE.x * 0.5, 0.0));
    assert_eq!(phone.app.screen(), Screen::Viewer(2), "back at fit size, swipes work again");
}

#[test]
fn a_tap_hides_the_top_bar_and_a_double_tap_does_not() {
    let mut phone = Phone::new(Session::with_demo());
    phone.app.open(1);
    phone.settle();
    assert!(phone.shows("2 / "));
    phone.double_tap(middle());
    phone.time += 1.0;
    phone.frame(vec![]);
    assert!(phone.app.viewer().chrome, "a double tap zooms only");
    phone.tap(middle());
    phone.frame(vec![]);
    assert!(!phone.app.viewer().chrome, "a single tap hides the bar");
    assert!(!phone.shows("2 / "));
}

#[test]
fn a_memory_warning_lets_go_of_pictures_and_the_screen_comes_back() {
    let mut phone = Phone::new(Session::with_demo());
    phone.app.open(0);
    phone.settle();
    assert!(phone.app.texture_bytes() > 0);
    phone.app.on_memory_warning();
    assert_eq!(phone.app.texture_bytes(), 0);
    phone.settle();
    assert!(phone.app.texture_bytes() > 0, "what is on screen is asked for again");
}

#[test]
fn the_viewer_keeps_pictures_at_screen_size_not_the_originals() {
    let mut phone = Phone::new(Session::with_demo());
    phone.app.open(1);
    phone.settle();
    let [w, h] = phone.app.largest_picture();
    assert!(w > 0, "the photo arrived");
    assert!(w as f32 <= (PHONE.x * crate::PPP).ceil() && h as f32 <= (PHONE.y * crate::PPP).ceil(), "{w}×{h} is inside the screen");
}

#[test]
fn pausing_saves_the_library_so_a_killed_app_keeps_its_photos() {
    let files = scratch("pause");
    let paths = demo_jpegs(&files, 2);
    let lib = scratch("pause-lib");
    {
        let mut phone = Phone::new(disk_session(&lib));
        let ctx = phone.view.ctx.clone();
        phone.app.import_paths(&paths, &ctx);
        phone.settle();
        phone.app.on_pause();
        // never closed: as when the system ends a background app (which also frees its lock)
        phone.app.session.release_library_lock();
        std::mem::forget(phone);
    }
    let mut again = disk_session(&lib);
    assert_eq!(again.visible_cloned().len(), paths.len());
}
