use super::*;
use crate::app::{App, Message, graphics::Action};
use crate::canvas::Edit;
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::document::{Annotation, Point};
use reshiki::graphics::{BracketSides, Graphic, GraphicKind, GraphicStyle, LinePattern};
use reshiki::palette::Color as Paint;

/// One default-styled selected rectangle at the origin, plus an unselected
/// sampler rectangle carrying `stroke` and `fill` away from it, so a sample
/// always changes the selection.
fn shapes_app(stroke: Paint, fill: Option<Paint>) -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let style = GraphicStyle {
        stroke,
        fill,
        ..GraphicStyle::default()
    };
    let rect = |id: u64, origin: Point| {
        Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            origin,
            Point::new(origin.x + 80., origin.y + 40.),
            style.clone(),
            BracketSides::Both,
            false,
        )
    };
    app.tab.doc = Document::default();
    app.tab.doc.graphics = vec![
        Graphic::dragged(
            1,
            GraphicKind::Rectangle,
            Point::new(0., 0.),
            Point::new(80., 40.),
            GraphicStyle::default(),
            BracketSides::Both,
            false,
        ),
        rect(2, Point::new(400., 300.)),
    ];
    app.tab.saved = app.tab.doc.clone();
    app.tab.selected = vec![1];
    app.sync_graphics();
    app
}

/// The sampler rectangle's centre, where a click lands on its own colors.
fn sampler() -> World {
    Point::new(440., 320.)
}

/// Bare canvas far from every object.
fn blank() -> World {
    Point::new(-900., -700.)
}

fn sample(app: &mut App, at: World) {
    let _ = app.update(Message::Canvas(Edit::SampleColor(at, 12.)));
}

#[test]
fn arming_sets_the_target_and_hint_and_pressing_again_disarms() {
    let mut app = shapes_app(Paint::Ink, None);
    assert_eq!(app.tab.color_pick, None);
    let _ = app.update(Message::Graphics(Action::Pick(Field::Stroke)));
    assert_eq!(
        app.tab.color_pick,
        Some(Pick {
            pane: Pane::Graphic,
            field: Field::Stroke
        })
    );
    assert_eq!(
        app.status,
        "Click the drawing to pick the stroke color · Esc or right-click cancels"
    );
    // The pane renders its armed eyedropper while the pick waits.
    let _ = app.graphic_panel();
    // Pressing the armed control again disarms without touching anything.
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Graphics(Action::Pick(Field::Stroke)));
    assert_eq!(app.tab.color_pick, None);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn sampling_a_shape_writes_its_stroke_to_the_selection_in_one_undo_step() {
    let sampled = Paint::Custom([17, 126, 108]);
    let mut app = shapes_app(sampled, Some(Paint::Custom([220, 239, 233])));
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    app.arm_color_pick(Pane::Graphic, Field::Stroke);
    sample(&mut app, sampler());
    assert!(
        app.tab.color_pick.is_none(),
        "the pick ends after one sample"
    );
    assert_eq!(app.tab.doc.graphics[0].style.stroke, sampled);
    assert_eq!(app.tab.revision, revision + 1);
    let after = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "one undo restores the entire edit");
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
}

#[test]
fn sampling_an_atom_copies_its_explicit_color_over_the_element_theme() {
    let mut app = shapes_app(Paint::Ink, None);
    let at = Point::new(400., 500.);
    app.tab.doc.color_theme = ColorTheme::Jmol;
    app.tab.doc.add_atom("N", Point::new(300., 500.));
    let oxygen = app.tab.doc.add_atom("O", at);
    let color = Paint::Custom([17, 126, 108]);
    let atom = app.tab.doc.atom_mut(oxygen).unwrap();
    atom.text_style = Some(reshiki::typography::TextStyle {
        color,
        ..Default::default()
    });
    atom.display.color_override = true;
    let before = app.tab.doc.clone();
    app.arm_color_pick(Pane::Graphic, Field::Stroke);
    sample(&mut app, at);
    assert_eq!(app.tab.doc.graphics[0].style.stroke, color);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn sampling_an_atom_copies_the_displayed_jmol_color_on_each_canvas() {
    for canvas in CanvasTheme::ALL {
        let mut app = shapes_app(Paint::Ink, None);
        let at = Point::new(400., 500.);
        app.tab.doc.canvas_theme = canvas;
        app.tab.doc.color_theme = ColorTheme::Jmol;
        app.tab.doc.add_atom("O", at);
        let rgb = ColorTheme::Jmol.element_color("O", canvas);
        assert_ne!(rgb, canvas.color([0; 3]));
        app.arm_color_pick(Pane::Graphic, Field::Fill);
        sample(&mut app, at);
        assert_eq!(app.tab.doc.graphics[0].style.fill, Some(Paint::Custom(rgb)));
    }
}

#[test]
fn sampling_a_plain_atom_keeps_document_ink() {
    let mut app = shapes_app(Paint::Ink, None);
    let at = Point::new(400., 500.);
    app.tab.doc.add_atom("O", at);
    app.arm_color_pick(Pane::Graphic, Field::Fill);
    sample(&mut app, at);
    assert_eq!(app.tab.doc.graphics[0].style.fill, Some(Paint::Ink));
}

#[test]
fn sampling_bare_canvas_fills_with_the_document_background() {
    let mut app = shapes_app(Paint::Ink, None);
    let before = app.tab.doc.clone();
    app.arm_color_pick(Pane::Graphic, Field::Fill);
    sample(&mut app, blank());
    assert_eq!(app.tab.doc.graphics[0].style.fill, Some(Paint::Paper));
    assert_ne!(app.tab.doc, before);
    assert_eq!(app.tab.color_pick, None);
}

#[test]
fn an_unfilled_shape_samples_the_paper_through_it() {
    let mut app = shapes_app(Paint::Ink, None);
    app.arm_color_pick(Pane::Graphic, Field::Fill);
    sample(&mut app, sampler());
    assert_eq!(
        app.tab.doc.graphics[0].style.fill,
        Some(Paint::Paper),
        "a shape with no fill shows the document background"
    );
}

#[test]
fn the_stroke_settings_eyedropper_copies_width_and_pattern_in_one_undo_step() {
    let width = 3.5;
    let pattern = LinePattern::Dashed;
    let mut app = shapes_app(Paint::Ink, None);
    // The sampler rectangle carries a border the selection does not, and a
    // fill so its inside stays hittable (an unfilled shape has no area).
    app.tab.doc.graphics[1].style.fill = Some(Paint::Paper);
    app.tab.doc.graphics[1].style.width_pt = width;
    app.tab.doc.graphics[1].style.pattern = pattern;
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    let _ = app.update(Message::Graphics(Action::Pick(Field::StrokeSettings)));
    assert_eq!(
        app.tab.color_pick,
        Some(Pick {
            pane: Pane::Graphic,
            field: Field::StrokeSettings
        })
    );
    assert_eq!(
        app.status,
        "Click the drawing to copy its border stroke settings (line width and style) \u{b7} Esc or right-click cancels"
    );
    // The pane renders its armed stroke-settings eyedropper while the pick waits.
    let _ = app.graphic_panel();
    sample(&mut app, sampler());
    assert!(
        app.tab.color_pick.is_none(),
        "the pick ends after one sample"
    );
    assert_eq!(app.tab.doc.graphics[0].style.width_pt, width);
    assert_eq!(app.tab.doc.graphics[0].style.pattern, pattern);
    assert_eq!(
        app.status,
        format!("Picked the border stroke settings: {width} pt, {pattern}")
    );
    assert_eq!(app.tab.revision, revision + 1, "one undo step");
    let after = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "one undo restores the entire edit");
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
}

#[test]
fn stroke_settings_from_bare_canvas_take_the_document_default_line() {
    let mut app = shapes_app(Paint::Ink, None);
    app.tab.doc.drawing_style.line_width_pt = 1.75;
    app.arm_color_pick(Pane::Graphic, Field::StrokeSettings);
    sample(&mut app, blank());
    assert_eq!(
        app.tab.doc.graphics[0].style.width_pt, 1.75,
        "an object-less sample copies the document's default line"
    );
    assert_eq!(app.tab.doc.graphics[0].style.pattern, LinePattern::Solid);
    assert_eq!(app.tab.color_pick, None);
}

#[test]
fn the_text_pane_copies_border_stroke_settings_to_the_selected_background() {
    let mut app = shapes_app(Paint::Ink, None);
    // A fill keeps the sampler rectangle's inside hittable.
    app.tab.doc.graphics[1].style.fill = Some(Paint::Paper);
    app.tab.doc.graphics[1].style.width_pt = 2.5;
    app.tab.doc.graphics[1].style.pattern = LinePattern::Dotted;
    app.tab.doc.annotations = vec![Annotation {
        id: 9,
        position: Point::new(20., 30.),
        text: "A caption".into(),
        format: Default::default(),
        angle: 0.,
        background: None,
    }];
    app.tab.selected = vec![9];
    app.sync_typography();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(
        crate::app::typography::background::Action::Pick(Field::StrokeSettings),
    ));
    assert_eq!(
        app.tab.color_pick,
        Some(Pick {
            pane: Pane::TextBackground,
            field: Field::StrokeSettings
        })
    );
    sample(&mut app, sampler());
    let background = app.tab.doc.annotations[0].background.clone();
    let (width, pattern) = (
        background
            .as_ref()
            .map(|background| background.style.width_pt),
        background
            .as_ref()
            .map(|background| background.style.pattern),
    );
    assert_eq!(width, Some(2.5));
    assert_eq!(pattern, Some(LinePattern::Dotted));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "one undo step");
}

#[test]
fn explicit_tool_choices_disarm_the_picker_before_the_next_sample() {
    use crate::canvas::Tool;

    let symbol = GraphicKind::Symbol(reshiki::scientific::SymbolKind::CirclePlus);
    for (message, tool) in [
        (Message::Tool(Tool::Select), Tool::Select),
        (Message::Element("N".into()), Tool::Atom),
        (
            Message::Shortcut(crate::app::shortcuts::Action::SelectRing(5)),
            Tool::Ring,
        ),
        (Message::AromaticRing(true), Tool::Ring),
        (
            Message::ArrowStyle(reshiki::arrows::Preset::Curved),
            Tool::Arrow,
        ),
        (
            Message::Graphics(Action::ScientificKind(symbol)),
            Tool::Graphic(symbol),
        ),
    ] {
        let mut app = shapes_app(Paint::Custom([17, 126, 108]), None);
        let before = app.tab.doc.clone();
        let _ = app.update(Message::Graphics(Action::Pick(Field::Stroke)));
        assert!(app.tab.color_pick.is_some());
        let _ = app.update(message);
        assert_eq!(app.tool, tool);
        assert_eq!(app.tab.color_pick, None);
        // A sample already queued by the old canvas cannot change the drawing.
        sample(&mut app, sampler());
        assert_eq!(app.tab.doc, before);
    }
}

#[test]
fn changing_the_selection_retires_the_pick_but_reordering_and_styling_it_do_not() {
    let mut app = shapes_app(Paint::Ink, None);
    let before = app.tab.doc.clone();
    app.arm_color_pick(Pane::Graphic, Field::Fill);
    let _ = app.update(Message::Canvas(Edit::Select(vec![2])));
    assert_eq!(app.tab.selected, [2]);
    assert!(app.tab.color_pick.is_none());
    sample(&mut app, blank());
    assert_eq!(app.tab.doc, before);

    let _ = app.update(Message::Canvas(Edit::Select(vec![1, 2])));
    app.arm_color_pick(Pane::Graphic, Field::Fill);
    let _ = app.update(Message::Canvas(Edit::Select(vec![2, 1])));
    let _ = app.update(Message::Graphics(Action::Style(GraphicChange::Width(2.))));
    assert!(app.tab.color_pick.is_some());
    sample(&mut app, blank());
    assert!(
        app.tab
            .doc
            .graphics
            .iter()
            .all(|g| g.style.width_pt == 2. && g.style.fill == Some(Paint::Paper))
    );
    assert_eq!(app.tab.selected, [2, 1]);
}

#[test]
fn undo_and_redo_retire_queued_samples_even_with_the_same_target() {
    let mut app = shapes_app(Paint::Custom([17, 126, 108]), Some(Paint::Paper));
    let original = app.tab.doc.clone();
    let _ = app.update(Message::Graphics(Action::Style(GraphicChange::Width(2.))));
    let edited = app.tab.doc.clone();
    assert_ne!(edited, original);
    for (action, expected) in [(Message::Undo, original), (Message::Redo, edited)] {
        app.arm_color_pick(Pane::Graphic, Field::Stroke);
        let _ = app.update(action);
        assert_eq!(app.tab.selected, [1]);
        assert!(app.tab.color_pick.is_none());
        let status = app.status.clone();
        sample(&mut app, sampler());
        assert_eq!(app.tab.doc, expected);
        assert_eq!(app.status, status);
    }
}

#[test]
fn escape_and_right_click_cancel_the_pick_without_touching_the_drawing() {
    for cancel in [Message::Escape, Message::Canvas(Edit::StopColorPick)] {
        let mut app = shapes_app(Paint::Ink, None);
        let before = app.tab.doc.clone();
        app.arm_color_pick(Pane::Graphic, Field::Stroke);
        let _ = app.update(cancel);
        assert_eq!(app.tab.color_pick, None);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.status, "Color picking canceled");
        // A stale sample after cancelling changes nothing.
        let revision = app.tab.revision;
        app.arm_color_pick(Pane::Graphic, Field::Fill);
        app.cancel_color_pick();
        sample(&mut app, sampler());
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.revision, revision);
    }
}

#[test]
fn the_text_pane_applies_the_sample_to_the_selected_captions_background() {
    let fill = Paint::Custom([17, 126, 108]);
    let mut app = shapes_app(Paint::Ink, Some(fill));
    app.tab.doc.annotations = vec![Annotation {
        id: 9,
        position: Point::new(20., 30.),
        text: "A caption".into(),
        format: Default::default(),
        angle: 0.,
        background: None,
    }];
    app.tab.selected = vec![9];
    app.sync_typography();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(
        crate::app::typography::background::Action::Pick(Field::Fill),
    ));
    assert_eq!(
        app.tab.color_pick,
        Some(Pick {
            pane: Pane::TextBackground,
            field: Field::Fill
        })
    );
    sample(&mut app, sampler());
    let painted = app.tab.doc.annotations[0]
        .background
        .as_ref()
        .and_then(|background| background.style.fill);
    assert_eq!(painted, Some(fill));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "one undo step");
}

/// A caption at the origin with `format` and `background`, unselected, so a
/// sample of it changes the selected rectangle instead.
fn caption_app(
    format: reshiki::typography::TextFormat,
    background: Option<reshiki::document::TextboxBackground>,
) -> App {
    let mut app = shapes_app(Paint::Ink, None);
    app.tab.doc.annotations = vec![Annotation {
        id: 9,
        position: Point::new(20., 30.),
        text: "A caption".into(),
        format,
        angle: 0.,
        background,
    }];
    app.tab.selected = vec![1];
    app.sync_typography();
    app
}

#[test]
fn a_colored_caption_samples_its_text_color() {
    let color = Paint::Custom([17, 126, 108]);
    let format = reshiki::typography::TextFormat {
        style: reshiki::typography::TextStyle {
            color,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut app = caption_app(format, None);
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    app.arm_color_pick(Pane::Graphic, Field::Stroke);
    let centre = app.tab.doc.annotations[0].centre();
    sample(&mut app, centre);
    assert_eq!(
        app.tab.doc.graphics[0].style.stroke, color,
        "a caption samples its own text color, not ink"
    );
    assert_eq!(app.tab.revision, revision + 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "one undo step");
}

#[test]
fn a_caption_with_a_painted_background_samples_the_background_colors() {
    let border = Paint::Custom([17, 126, 108]);
    let fill = Paint::Custom([220, 239, 233]);
    let background = reshiki::document::TextboxBackground {
        style: GraphicStyle {
            stroke: border,
            fill: Some(fill),
            width_pt: 1.5,
            ..GraphicStyle::default()
        },
        padding_pt: 4.,
    };
    // The Fill field samples the painted background's fill…
    let mut app = caption_app(Default::default(), Some(background.clone()));
    app.arm_color_pick(Pane::Graphic, Field::Fill);
    let centre = app.tab.doc.annotations[0].centre();
    sample(&mut app, centre);
    assert_eq!(app.tab.doc.graphics[0].style.fill, Some(fill));
    // …and the Stroke field its border color.
    let mut app = caption_app(Default::default(), Some(background));
    app.arm_color_pick(Pane::Graphic, Field::Stroke);
    let centre = app.tab.doc.annotations[0].centre();
    sample(&mut app, centre);
    assert_eq!(app.tab.doc.graphics[0].style.stroke, border);
}

/// A horizontal arrow with `style`, far from the selected rectangle.
fn arrow_app(style: &reshiki::arrows::ArrowStyle) -> App {
    let mut app = shapes_app(Paint::Ink, None);
    app.tab.doc.arrows = vec![reshiki::document::Arrow {
        id: 5,
        start: Point::new(400., 500.),
        end: Point::new(560., 500.),
        start_anchor: None,
        end_anchor: None,
        kind: "forward".into(),
        control: None,
        cubic: None,
        nodes: vec![],
        style: Some(style.clone()),
        purpose: Default::default(),
        arc: None,
    }];
    app.tab.selected = vec![1];
    app
}

#[test]
fn an_arrow_samples_its_own_color_and_line() {
    let color = Paint::Custom([17, 126, 108]);
    let style = reshiki::arrows::ArrowStyle {
        color,
        width_pt: 2.5,
        pattern: LinePattern::Dashed,
        ..Default::default()
    };
    let mut app = arrow_app(&style);
    let before = app.tab.doc.clone();
    // The color fields answer with the arrow's own color, not ink.
    app.arm_color_pick(Pane::Graphic, Field::Stroke);
    sample(&mut app, Point::new(480., 500.));
    assert_eq!(
        app.tab.doc.graphics[0].style.stroke, color,
        "an arrow samples its own color, not ink"
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);

    // The stroke-settings target answers with the arrow's own line.
    let mut app = arrow_app(&style);
    app.arm_color_pick(Pane::Graphic, Field::StrokeSettings);
    sample(&mut app, Point::new(480., 500.));
    assert_eq!(app.tab.doc.graphics[0].style.width_pt, 2.5);
    assert_eq!(app.tab.doc.graphics[0].style.pattern, LinePattern::Dashed);
}
