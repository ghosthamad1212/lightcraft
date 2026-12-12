use lightcraft_film_color::metrics::{de2000, lab_of_xyz_d50, xyz_d50_of_lab};

#[test]
fn the_colour_difference_matches_published_ciede2000_values() {
    // Sharma, Wu and Dalal (2005), table 1: pairs 1, 7, 13 (hue on either side of 0°), 17, 25, 34.
    for (a, b, want) in [
        ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
        ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
        ([50.0, 2.49, -0.001], [50.0, -2.49, 0.0009], 7.1792),
        ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
        ([60.2574, -34.0099, 36.2677], [60.4626, -34.1751, 39.4387], 1.2644),
        ([2.0776, 0.0795, -1.1350], [0.9033, -0.0636, -0.5514], 0.9082),
    ] {
        let got = de2000(a, b);
        assert!((got - want).abs() < 1e-3, "{a:?} {b:?}: {got} vs {want}");
        assert!((de2000(b, a) - got).abs() < 1e-9, "not symmetric");
    }
}

#[test]
fn lab_and_xyz_round_trip() {
    for lab in [[95.19, -1.03, 2.93], [20.64, 0.07, -0.46], [28.37, 15.42, -49.8], [4.0, 10.0, -3.0]] {
        let back = lab_of_xyz_d50(xyz_d50_of_lab(lab));
        assert!(de2000(lab, back) < 1e-6, "{lab:?} → {back:?}");
    }
}
