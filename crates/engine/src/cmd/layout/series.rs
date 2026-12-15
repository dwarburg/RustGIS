//! Map series.

use super::*;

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
/// every page runs off the UI thread but steps its pages here too, so each prints as it shows.
pub(in crate::cmd::layout) fn series_page(s: &mut Session, p: &Value) -> CmdResult {
    let li = index(s, p)?;
    let (layer, field) = series_layer(s, li)?.ok_or("the layout has no map series")?;
    let n = layer.dataset.features.len();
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
    // (#4496). A feature without geometry (common in CSV and GeoJSON) leaves the frame where it was.
    let name = if page < n { rustgis_map::layout::series_page_name(layer, field, page) } else { String::new() };
    // A feature the map can't place either (none of it converts, or it's all past the map's
    // horizon) leaves the frame where it was too.
    let el = l.element(sr.frame).ok_or("no such frame")?;
    let ElementKind::MapFrame { bearing, .. } = &el.kind else { return Err("no such frame".into()) };
    let m = frame_map(s, l, sr.frame)?;
    let plane = rustgis_map::layout::series_plane(layer, &m.flat(), page, sr.margin);
    let placed = if plane.is_empty() {
        None
    } else {
        Some(rustgis_map::layout::fit_scale_plane_exact(m, &plane, (el.w, el.h), *bearing).ok_or("nothing to zoom to")?)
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
    Ok(json!({"page": page, "pages": n, "name": name}))
}
