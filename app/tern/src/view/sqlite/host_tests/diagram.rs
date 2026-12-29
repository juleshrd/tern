use stencil_math::{Rect, Vec2};
use stencil_ui::{InputEvent, Key, Modifiers, NodeId, Pointer, PointerButton};

use super::super::{Area, block_of, show_area};
use crate::view::Tern;

fn app_with_tables(tables: &[&str]) -> (tempfile::TempDir, Tern, u64) {
	let (tmp, mut app, id) = super::shortcut_app([]);
	for table in tables {
		let sql = format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY, value TEXT);");
		super::super::world::Script::Exec(sql.into())
			.run(&mut app)
			.unwrap();
		super::until(&mut app, "create table", super::super::settled);
	}
	show_area(&mut app, id, Area::Diagram);
	super::until(&mut app, "show diagram", super::super::settled);
	finish_flight(&mut app);
	(tmp, app, id)
}

fn finish_flight(app: &mut Tern) {
	app.ui.update(app.ui.now + 250.0);
	app.drain_deferred();
	super::super::tick(app, false);
}

fn send(app: &mut Tern, event: InputEvent) {
	app.ui.handle_input(event);
	app.drain_deferred();
}

fn key(app: &mut Tern, key: Key) {
	send(app, InputEvent::KeyDown {
		key,
		repeat: false,
		mods: Modifiers::default(),
		physical: Default::default(),
	});
	send(app, InputEvent::KeyUp { key, mods: Modifiers::default(), physical: Default::default() });
}

fn click(app: &mut Tern, at: Vec2) {
	send(app, InputEvent::PointerDown {
		x:       at.x,
		y:       at.y,
		pointer: Pointer::MOUSE,
		mods:    Modifiers::default(),
		clicks:  1,
		button:  PointerButton::Primary,
	});
	send(app, InputEvent::PointerUp {
		x:       at.x,
		y:       at.y,
		pointer: Pointer::MOUSE,
		mods:    Modifiers::default(),
		button:  PointerButton::Primary,
	});
}

fn drag(app: &mut Tern, from: Vec2, to: Vec2) {
	send(app, InputEvent::PointerDown {
		x:       from.x,
		y:       from.y,
		pointer: Pointer::MOUSE,
		mods:    Modifiers::default(),
		clicks:  1,
		button:  PointerButton::Primary,
	});
	send(app, InputEvent::PointerMove {
		x:       to.x,
		y:       to.y,
		pointer: Pointer::MOUSE,
		mods:    Modifiers::default(),
	});
	send(app, InputEvent::PointerUp {
		x:       to.x,
		y:       to.y,
		pointer: Pointer::MOUSE,
		mods:    Modifiers::default(),
		button:  PointerButton::Primary,
	});
}

fn header(app: &Tern, name: &str) -> NodeId {
	app.ui
		.query_all(".sq-diagram.on .sq-dg-t-head")
		.unwrap()
		.into_iter()
		.find(|node| app.ui.text_content(*node) == name)
		.unwrap()
}

fn canvas(app: &Tern) -> NodeId {
	app.ui
		.query_all(".sq-diagram.on .sq-dg-canvas")
		.unwrap()
		.into_iter()
		.next()
		.unwrap()
}

fn rect(app: &mut Tern, node: NodeId) -> Rect {
	app.ui.rect(node).raw()
}

fn body_point(app: &mut Tern, header: NodeId) -> Vec2 {
	let rect = rect(app, header);
	Vec2::new(rect.center().x, rect.y + rect.h * 1.5)
}

fn assert_rect_near(actual: Rect, expected: Rect) {
	assert!(
		(actual.x - expected.x).abs() < 0.5
			&& (actual.y - expected.y).abs() < 0.5
			&& (actual.w - expected.w).abs() < 0.5
			&& (actual.h - expected.h).abs() < 0.5,
		"{actual:?} should be near {expected:?}",
	);
}

fn assert_browse_table(app: &Tern, id: u64, name: &str) {
	let block = block_of(&app.session, id).unwrap();
	assert_eq!(block.area, Area::Browse);
	assert_eq!(
		block.project.browse_tabs[block.project.current_browse_tab].table,
		stencil_db::sqlite::ObjectId::main(name)
	);
}

#[test]
fn overlapping_body_drags_and_opens_top_table() {
	let (_tmp, mut app, id) = app_with_tables(&["alpha", "bravo"]);
	let alpha = header(&app, "alpha");
	let bravo = header(&app, "bravo");
	let alpha_initial = rect(&mut app, alpha);
	let bravo_initial = rect(&mut app, bravo);

	drag(&mut app, bravo_initial.center(), alpha_initial.center());
	let bravo_overlapped = rect(&mut app, bravo);
	assert_rect_near(rect(&mut app, alpha), alpha_initial);
	assert_rect_near(bravo_overlapped, alpha_initial);

	let overlap = body_point(&mut app, bravo);
	drag(&mut app, overlap, Vec2::new(overlap.x + 16.0, overlap.y + 4.0));
	assert_eq!(rect(&mut app, alpha), alpha_initial);
	assert_ne!(rect(&mut app, bravo), bravo_overlapped);

	click(&mut app, overlap);
	super::until(&mut app, "open bravo", super::super::settled);
	assert_browse_table(&app, id, "bravo");
}

#[test]
fn tab_reveals_header_and_fit_restores_diagram() {
	let (_tmp, mut app, id) = app_with_tables(&["alpha", "bravo", "charlie", "delta"]);
	let canvas = canvas(&app);
	let headers = ["alpha", "bravo", "charlie", "delta"].map(|name| header(&app, name));
	let initial_canvas = rect(&mut app, canvas);
	let initial = headers.map(|node| rect(&mut app, node));
	assert!(
		initial
			.iter()
			.all(|header| initial_canvas.contains_rect(header))
	);

	click(
		&mut app,
		Vec2::new(
			initial_canvas.x + initial_canvas.w - 8.0,
			initial_canvas.y + initial_canvas.h - 8.0,
		),
	);
	for _ in 0..4 {
		key(&mut app, Key::Char('+'));
	}
	assert!(!rect(&mut app, canvas).contains_rect(&rect(&mut app, headers[0])));

	key(&mut app, Key::Tab);
	assert_eq!(app.ui.focused(), Some(headers[0]));
	assert!(rect(&mut app, canvas).contains_rect(&rect(&mut app, headers[0])));

	let zoomed_width = rect(&mut app, headers[0]).w;
	key(&mut app, Key::Char('0'));
	app.ui.update(app.ui.now + 60.0);
	super::super::tick(&mut app, false);
	let gliding_width = rect(&mut app, headers[0]).w;
	assert!(initial[0].w < gliding_width && gliding_width < zoomed_width);
	finish_flight(&mut app);
	assert_rect_near(rect(&mut app, canvas), initial_canvas);
	for (index, node) in headers.iter().enumerate() {
		assert_rect_near(rect(&mut app, *node), initial[index]);
	}

	let open_at = body_point(&mut app, headers[0]);
	click(&mut app, open_at);
	super::until(&mut app, "open alpha", super::super::settled);
	assert_browse_table(&app, id, "alpha");
}
