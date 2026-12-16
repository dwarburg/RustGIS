//! Map series.

use super::*;
use rustgis_data::loss::LossCode;

/// Said for the pages a step leaves the frame on (`changed.series-frame`).
const SERIES_FRAME_KEPT: &str =
    "{n} map series page(s) left the frame where it was: the page's feature has no geometry, or none the frame's map can place";

/// Said for the pages a step fits by the box round their feature (`approximated.series-fit`).
const SERIES_FIT_BOXED: &str = "{n} map series page(s) fitted to the box round a feature of more than 20,000 places, converted as a box to the frame's map, so with more room round it than its margin";

pub(in crate::cmd::layout) fn series(s: &mut Session, p: &Value) -> CmdResult {
    let li = index(s, p)?;
    if b(p, "off").unwrap_or(false) {
        if let Some(l) = s.project.layouts.get_mut(li) {
            l.series = None;
        }
        return Ok(Value::Null);
    }
    let l = s.project.layouts.get(li).ok_or("no layout")?;
    let frame = frame_of(l, p)?;
    let map = match l.element(frame).map(|e| &e.kind) {
        Some(ElementKind::MapFrame { map, .. }) => map.clone(),
        _ => return Err("no such frame".into()),
    };
    let m = frame_map(s, l, frame)?;
    let layer = crate::cmd::given_layer(m, p, "layer").ok_or("layer is required")??;
    if layer.is_raster() {
        return Err(format!("no feature layer '{}' in {map}", layer.name));
    }
    rustgis_map::layout::require_series_index(layer)?;
    if layer.dataset.features.is_empty() {
        return Err("the index layer has no features".into());
    }
    let name_field = match ps(p, "nameField") {
        Some(fl) => layer
            .dataset
            .field_index(fl)
            .and_then(|i| layer.dataset.fields.get(i))
            .map(|f| f.name.clone())
            .ok_or_else(|| format!("no field '{fl}'"))?,
        None => layer.labels.default.field.clone(),
    };
    let layer = crate::cmd::own_name(m, layer)?.to_string();
    let margin = f(p, "margin").unwrap_or(0.1).clamp(0.0, 5.0);
    if let Some(l) = s.project.layouts.get_mut(li) {
        l.series = Some(MapSeries { frame, layer, name_field, margin, page: 0 });
    }
    series_page(s, &json!({"layout": li, "page": 0}))
}

/// The page names of a layout's map series, refusing a partial index.
pub fn series_pages(s: &Session, li: usize) -> Result<Option<Vec<String>>, String> {
    Ok(series_layer(s, li)?
        .map(|(layer, fi)| (0..layer.dataset.features.len()).map(|r| rustgis_map::layout::series_page_name(layer, fi, r)).collect()))
}

/// A map series' page count and the name of `page`, without naming every page.
pub fn series_info(s: &Session, li: usize, page: usize) -> Result<Option<(usize, String)>, String> {
    Ok(series_layer(s, li)?.map(|(layer, fi)| {
        let n = layer.dataset.features.len();
        (n, if page < n { rustgis_map::layout::series_page_name(layer, fi, page) } else { String::new() })
    }))
}

/// A map series' index layer and its name field.
pub(in crate::cmd::layout) fn series_layer(
    input: &impl crate::cmd::InputSource,
    li: usize,
) -> Result<Option<(&rustgis_map::Layer, Option<usize>)>, String> {
    let context = input.input_context();
    let s = &context;
    let Some(layout) = s.project.layouts.get(li) else { return Ok(None) };
    Ok(layout.series_index(&s.project.maps)?)
}

/// Steps a layout's map series to a page, fitting its frame to the page's feature. It runs on the
/// UI thread: a step reads one feature's places in its own system, as drawing the page does, and
/// converts them to the map only up to a bound (`rustgis_map::layout::series_plane`). An export of
/// every page runs off the UI thread but steps its pages by [`series_step`] too, so each prints as
/// it shows, and says how they fitted once for all of them.
/// A page whose feature the map can't place, or that is fitted by its box past the bound, is said
/// with its loss code.
pub(in crate::cmd::layout) fn series_page(s: &mut Session, p: &Value) -> CmdResult {
    let (stepped, fit) = series_step(s, p)?;
    say_series_fits(s, fit.tally());
    Ok(stepped)
}

/// How a step fitted its page's frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::cmd::layout) enum SeriesFit {
    /// To the feature as the frame's map draws it.
    Drawn,
    /// To the box round a feature past `SERIES_DRAWN_MAX_VERTICES`, converted as a box.
    Boxed,
    /// Not at all: the feature has no geometry, or none the map can place.
    Kept,
}

impl SeriesFit {
    /// Pages left where they were and pages fitted by their box: one, or none.
    pub(in crate::cmd::layout) fn tally(self) -> (u32, u32) {
        (u32::from(self == Self::Kept), u32::from(self == Self::Boxed))
    }
}

/// Says `kept` pages left the frame where it was and `boxed` pages were fitted by their box, each
/// kind once with its count: for one step, or every page of an export.
pub(in crate::cmd::layout) fn say_series_fits(s: &mut Session, (kept, boxed): (u32, u32)) {
    s.notify_counted(Some(LossCode::ChangedSeriesFrame), SERIES_FRAME_KEPT, kept);
    s.notify_counted(Some(LossCode::ApproximatedSeriesFit), SERIES_FIT_BOXED, boxed);
}

/// [`series_page`] without saying how the page fitted: its result and how it fitted, for the
/// caller to say (an export of every page says each kind once).
pub(in crate::cmd::layout) fn series_step(s: &mut Session, p: &Value) -> Result<(Value, SeriesFit), String> {
    let li = index(s, p)?;
    let (layer, field) = series_layer(s, li)?.ok_or("the layout has no map series")?;
    let n = layer.dataset.features.len();
    // An index whose features were all deleted has no page to step to, as `layout.series` refuses.
    if n == 0 {
        return Err("the index layer has no features".into());
    }
    let l = s.project.layouts.get(li).ok_or("no layout")?;
    let sr = l.series.clone().ok_or("the layout has no map series")?;
    let page = match p.get("page") {
        Some(Value::String(t)) if t == "next" => (sr.page + 1).min(n.saturating_sub(1)),
        Some(Value::String(t)) if t == "previous" => sr.page.saturating_sub(1),
        Some(Value::String(t)) if t == "current" => sr.page.min(n.saturating_sub(1)),
        Some(v) => v
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .filter(|v| *v < n)
            .ok_or_else(|| format!("page must be 0 to {}", n.saturating_sub(1)))?,
        None => return Err("page is required".into()),
    };
    // The page's feature as the frame's map draws it, with the series margin, fitted edge to edge
    // (#4496).
    let name = if page < n { rustgis_map::layout::series_page_name(layer, field, page) } else { String::new() };
    let el = l.element(sr.frame).ok_or("no such frame")?;
    let ElementKind::MapFrame { bearing, .. } = &el.kind else { return Err("no such frame".into()) };
    let m = frame_map(s, l, sr.frame)?;
    let plane = rustgis_map::layout::series_plane(layer, &m.flat(), page, sr.margin);
    let placed = if plane.extent.is_empty() {
        None
    } else {
        Some(rustgis_map::layout::fit_scale_plane_exact(m, &plane.extent, (el.w, el.h), *bearing).ok_or("nothing to zoom to")?)
    };
    // A feature without geometry (common in CSV and GeoJSON), or none the map can place (none of
    // it converts, or it's all past the map's horizon), still steps to its page, so stepping and an
    // export of every page go past it, but leaves the frame where it was, for the caller to say.
    let fit = match placed {
        None => SeriesFit::Kept,
        Some(_) if plane.boxed => SeriesFit::Boxed,
        Some(_) => SeriesFit::Drawn,
    };
    if let Some((c, sc)) = placed
        && let Some(ElementKind::MapFrame { center, scale, .. }) =
            s.project.layouts.get_mut(li).and_then(|l| l.element_mut(sr.frame)).map(|e| &mut e.kind)
    {
        *center = c;
        *scale = sc;
    }
    if let Some(sr) = s.project.layouts.get_mut(li).and_then(|l| l.series.as_mut()) {
        sr.page = page;
    }
    Ok((json!({"page": page, "pages": n, "name": name}), fit))
}
