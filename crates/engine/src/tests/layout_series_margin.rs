//! A map series' margin is the whole room round its page's feature (#4496): `margin: 0` fits the
//! feature to the frame, with no spare added to it.

use crate::{Project, Session};
use rustgis_data::{Coord, Dataset, Field, FieldType, Geometry, GeometryType, Value as Cell};
use serde_json::json;

/// Three 1,500 × 1,000 m sheets in UTM zone 24S (EPSG:31984), 3 km apart, as in the issue, on a
/// map in `projection`, and a layout with a 210 × 140 mm frame: a sheet fills it at 1:7,143.
fn atlas(projection: &str) -> Session {
    let mut s = Session::new(Project::default());
    s.run("map.projection", &json!({"type": projection})).unwrap();
    let mut index = Dataset::new("Sheets", GeometryType::Polygon, vec![Field::new("name", FieldType::Text)]);
    // Held in its own system, as a file read in it is (`Dataset::coord_crs`).
    index.crs = rustgis_data::raster::Crs::from_epsg(31984);
    index.held_in = index.crs.unwrap();
    for k in 0..3 {
        let (x, y) = (360_000.0 + 3_000.0 * f64::from(k), 7_750_000.0);
        index.push(
            Some(Geometry::Polygon(vec![vec![vec![
                Coord::new(x, y),
                Coord::new(x + 1_500.0, y),
                Coord::new(x + 1_500.0, y + 1_000.0),
                Coord::new(x, y + 1_000.0),
                Coord::new(x, y),
            ]]])),
            vec![Cell::Text(format!("Sheet {}", k + 1))],
        );
    }
    s.map_mut().add_dataset(index);
    let map = s.map().name.clone();
    s.run("layout.new", &json!({"name": "L", "page": "a4", "orientation": "landscape", "template": "blank"})).unwrap();
    s.run("layout.addFrame", &json!({"layout": "L", "map": map, "x": 10, "y": 10, "w": 210, "h": 140})).unwrap();
    s
}

/// The scale of the series frame on `page` with `margin`.
fn page_scale(s: &mut Session, margin: f64, page: usize) -> f64 {
    s.run("layout.series", &json!({"layout": "L", "layer": "Sheets", "nameField": "name", "frame": 1, "margin": margin})).unwrap();
    s.run("layout.seriesPage", &json!({"layout": "L", "page": page})).unwrap();
    let l = &s.project.layouts[0];
    let frame = l.series.as_ref().unwrap().frame;
    match &l.element(frame).unwrap().kind {
        rustgis_map::layout::ElementKind::MapFrame { scale, .. } => *scale,
        other => panic!("the series frame isn't a map frame: {other:?}"),
    }
}

/// The scale that fits the longitude/latitude box round `page`'s sheet with no spare: the sheet
/// turned into longitude/latitude, then its box turned back.
fn box_scale(s: &Session, page: usize) -> f64 {
    let lonlat = s.map().layer_by_name("Sheets").unwrap().rows_extent([page]);
    rustgis_map::layout::fit_scale(s.map(), &lonlat, 210.0, 140.0).unwrap().1 / rustgis_map::layout::FIT_MARGIN
}

/// On a map in the sheets' own system, `margin: 0` shows a sheet edge to edge at the scale it
/// was sized for (to the projection's scale factor there: a frame's scale is of the ground), not
/// the 2.4% smaller one of its longitude/latitude box, turned twice by the grid's convergence; and
/// `margin: 0.1` adds exactly a tenth of it on each side, 1.2 times that scale.
#[test]
fn a_series_with_no_margin_fits_its_sheet_to_the_frame() {
    let mut s = atlas("EPSG:31984");
    let sized = 1_500.0 / 0.210;
    for page in 0..3 {
        let fitted = page_scale(&mut s, 0.0, page);
        assert!((fitted / sized - 1.0).abs() < 1e-3, "page {page}: 1:{fitted}, sized for 1:{sized}");
        let boxed = box_scale(&s, page);
        assert!(boxed > fitted * 1.02, "page {page}: the box's 1:{boxed} against 1:{fitted}");
        let spared = page_scale(&mut s, 0.1, page);
        assert!((spared / fitted - 1.2).abs() < 1e-9, "page {page}: 1:{spared} with 0.1, 1:{fitted} with none");
    }
}

/// On a map in another system (the next UTM zone, turned against these sheets), the frame fits
/// the sheet as that map draws it: turned (about 1.6° there), it needs more room than it was sized
/// for, and no more than its longitude/latitude box.
#[test]
fn a_series_fits_its_sheet_as_another_systems_map_draws_it() {
    let mut s = atlas("EPSG:31983");
    let sized = 1_500.0 / 0.210;
    let fitted = page_scale(&mut s, 0.0, 0);
    let boxed = box_scale(&s, 0);
    assert!(fitted > sized && fitted <= boxed * (1.0 + 1e-9), "1:{fitted}, sized for 1:{sized}, the box's 1:{boxed}");
}

/// In a frame turned 30°, `margin: 0` fits the sheet as the frame turns it, no corner cut: the
/// upright box round the turned 1,500 × 1,000 m sheet is 1,616 m tall (1,500 sin 30° +
/// 1,000 cos 30°), so it fills the 140 mm frame's height at 1.616 times the upright scale.
#[test]
fn a_series_in_a_turned_frame_fits_its_sheet_turned() {
    let mut s = atlas("EPSG:31984");
    let upright = page_scale(&mut s, 0.0, 0);
    s.run("layout.update", &json!({"layout": "L", "element": 1, "bearing": 30})).unwrap();
    let turned = page_scale(&mut s, 0.0, 0);
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let wanted = (1_500.0 * sin + 1_000.0 * cos) / 1_000.0;
    assert!((turned / upright - wanted).abs() < 1e-6, "1:{turned} turned, 1:{upright} upright, wanted {wanted} times");
}

/// In a frame turned a quarter turn, `margin: 0` fits the sheet on its side exactly: the box round
/// the turned sheet is 1,000 × 1,500 m, which fills the 140 mm frame's height at 1.5 times the
/// upright scale (the frame is wider than tall, so the turned sheet needs more room, not the same).
#[test]
fn a_series_in_a_quarter_turned_frame_fits_its_sheet_on_its_side() {
    let mut s = atlas("EPSG:31984");
    let upright = page_scale(&mut s, 0.0, 0);
    for bearing in [90, -90] {
        s.run("layout.update", &json!({"layout": "L", "element": 1, "bearing": bearing})).unwrap();
        let turned = page_scale(&mut s, 0.0, 0);
        assert!((turned / upright - 1.5).abs() < 1e-9, "{bearing}°: 1:{turned} turned, 1:{upright} upright");
    }
}
