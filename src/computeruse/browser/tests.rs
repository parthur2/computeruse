use super::*;

#[test]
fn frame_root_none_injects_deep_query_helpers() {
    let root = frame_root(None);
    assert!(root.contains("wrapRoot(document)"));
    assert!(root.contains("function deepQ"));
    assert!(root.contains("function deepQA"));
}

#[test]
fn frame_root_with_frame_wraps_iframe_doc() {
    let root = frame_root(Some("#main-frame"));
    assert!(root.contains("wrapRoot("));
    assert!(root.contains("\"#main-frame\""));
    assert!(root.contains(".contentDocument || document)"));
}

#[test]
fn click_opts_default_is_true() {
    let opts = ClickOpts::default();
    assert!(opts.is_default());
    let left = ClickOpts {
        button: Some("left".to_owned()),
        ..Default::default()
    };
    assert!(left.is_default());
}

#[test]
fn click_opts_non_default_is_false() {
    assert!(!ClickOpts {
        button: Some("right".to_owned()),
        ..Default::default()
    }
    .is_default());
    assert!(!ClickOpts {
        modifiers: vec!["ctrl".to_owned()],
        ..Default::default()
    }
    .is_default());
    assert!(!ClickOpts {
        offset: Some((5, 10)),
        ..Default::default()
    }
    .is_default());
}

#[test]
fn check_expression_uses_deepq_and_value() {
    let js = check_expression("#cb", true, None);
    assert!(js.contains("deepQ(doc,"));
    assert!(js.contains("true"));
    assert!(js.contains(".click()"));
}

#[test]
fn clear_expression_empties_value() {
    let js = clear_expression("#inp", None);
    assert!(js.contains("el.value = ''"));
    assert!(js.contains("input"));
}

#[test]
fn dragto_expression_dispatches_drag_events() {
    let js = dragto_expression("#src", "#dst", None);
    assert!(js.contains("dragstart"));
    assert!(js.contains("drop"));
    assert!(js.contains("dragend"));
    assert!(js.contains("DataTransfer"));
}

#[test]
fn query_expression_pierces_shadow_dom() {
    let js = query_expression(&QueryBy::Css(".inner".to_owned()), None);
    // frame_root injects deep helpers; the wrapped doc is a Proxy.
    assert!(js.contains("wrapRoot(document)"));
}

#[test]
fn locator_sel_is_default() {
    assert!(LocatorSel::default().is_default());
    assert!(!LocatorSel { index: Some(0), strict: false }.is_default());
    assert!(!LocatorSel { index: None, strict: true }.is_default());
}

#[test]
fn locator_count_expression_returns_count() {
    let js = locator_count_expression(".item", None);
    assert!(js.contains("locSelect"));
    assert!(js.contains("count"));
    assert!(js.contains("wrapRoot(document)"));
}

#[test]
fn bounding_box_expression_resolves_locator() {
    let loc = Some(LocatorSel { index: Some(2), strict: true });
    let js = bounding_box_expression(".btn", &loc, None);
    assert!(js.contains("locPick"));
    // index 2 + strict serialized into the JS call
    assert!(js.contains(", 2, true)"));
    assert!(js.contains("getBoundingClientRect"));
}

#[test]
fn get_attribute_expression_includes_attr() {
    let js = get_attribute_expression("a", "href", &None, None);
    assert!(js.contains("getAttribute"));
    assert!(js.contains("\"href\""));
}

#[test]
fn query_expression_label_alt_title_supported() {
    assert!(query_expression(&QueryBy::Label("Name".to_owned()), None).contains("label[for="));
    assert!(query_expression(&QueryBy::AltText("logo".to_owned()), None).contains("getAttribute('alt')"));
    assert!(query_expression(&QueryBy::Title("help".to_owned()), None).contains("[title]"));
}

#[test]
fn is_visible_expression_checks_geometry() {
    let js = is_visible_expression("#el", &None, None);
    assert!(js.contains("getBoundingClientRect"));
    assert!(js.contains("visibility"));
}

#[test]
fn scroll_into_view_expression_uses_locator() {
    let loc = Some(LocatorSel { index: Some(0), strict: false });
    let js = scroll_into_view_expression("#el", &loc, None);
    assert!(js.contains("scrollIntoView"));
    assert!(js.contains("locPick"));
}

#[test]
fn locator_evaluate_expression_binds_el() {
    let loc = Some(LocatorSel { index: Some(0), strict: false });
    let js = locator_evaluate_expression("#el", "el.innerText", &loc, None);
    assert!(js.contains("locPick"));
    assert!(js.contains("el.innerText"));
    assert!(js.contains("call(el)"));
}
