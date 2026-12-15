use super::*;

#[test]
fn field_rotation_reads_north_from_the_cd_matrix() {
    // Image rows run downward, so north up means declination falls
    // with y, and east left means right ascension falls with x.
    let scale = 1.0 / 3600.0;
    let (degrees, mirrored) =
        field_rotation_from_cd([[-scale, 0.0], [0.0, -scale]]).expect("a rotation");
    assert!(degrees.abs() < 1e-9, "north up reads as 0°, got {degrees}");
    assert!(!mirrored);
    // The same field turned a quarter turn so north points to image right.
    let (degrees, mirrored) =
        field_rotation_from_cd([[0.0, -scale], [scale, 0.0]]).expect("a rotation");
    assert!(
        (degrees - 90.0).abs() < 1e-9,
        "north right reads as +90°, got {degrees}"
    );
    assert!(!mirrored);
    // A mirrored field: north up but east on the right.
    let (_, mirrored) = field_rotation_from_cd([[scale, 0.0], [0.0, -scale]]).expect("a rotation");
    assert!(mirrored);
    assert!(field_rotation_from_cd([[0.0, 0.0], [0.0, 0.0]]).is_none());
}
