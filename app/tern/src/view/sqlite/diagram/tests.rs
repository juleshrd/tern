//! The canvas under real input: pointer, wheel, keys and focus.

use stencil_db::sqlite::ObjectId;
use stencil_math::{Rect, Vec2};
use stencil_ui::{InputEvent, Key, Modifiers, NodeId, Pointer, PointerButton, ScrollPhase};

use super::{
	super::{
		block_of,
		host_tests::{shortcut_app, until},
		settled, show_area, world,
	},
	DiagramAct, SqliteView,
};
use crate::{session::sqlite::Area, view::Tern};

/// Three linked tables; cards paint in name order (members, teams, visits).
const SCHEMA: &str = "CREATE TABLE teams(id INTEGER PRIMARY KEY); CREATE TABLE members(id INTEGER \
                      PRIMARY KEY, team_id INTEGER REFERENCES teams(id)); CREATE TABLE visits(id \
                      INTEGER PRIMARY KEY, member_id INTEGER REFERENCES members(id));";

struct Canvas {
	_dir: tempfile::TempDir,
	app:  Tern,
	id:   u64,
}

impl Canvas {
	/// The schema's diagram, fitted and at rest.
	fn new() -> Self {
		let (dir, app, id) = shortcut_app([]);
		let mut canvas = Self { _dir: dir, app, id };
		canvas.exec(SCHEMA);
		show_area(&mut canvas.app, id, Area::Diagram);
		canvas.act(DiagramAct::Fit);
		canvas
	}

	fn exec(&mut self, sql: &str) {
		world::Script::Exec(sql.into()).run(&mut self.app).unwrap();
		until(&mut self.app, "schema refresh", settled);
	}

	/// Runs what the last input deferred, and any flight to its end.
	fn settle(&mut self) {
		self.app.drain_deferred();
		self.app.ui.now += 1000.0;
		super::tick(&mut self.app);
		self.app.render();
	}

	fn act(&mut self, act: DiagramAct) {
		let root = self
			.app
			.stage
			.registered::<SqliteView>(self.id)
			.unwrap()
			.diagram
			.root;
		self.app.ui.emit(root, act);
		self.settle();
	}

	fn input(&mut self, event: InputEvent) {
		self.app.ui.handle_input(event);
		self.settle();
	}

	fn key(&mut self, key: Key) {
		self.input(InputEvent::KeyDown {
			key,
			mods: Modifiers::default(),
			repeat: false,
			physical: Default::default(),
		});
	}

	fn card(&self, name: &str) -> NodeId {
		let ui = &self.app.ui;
		let head = ui
			.query_all(".sq-diagram.on .sq-dg-t-head")
			.unwrap()
			.into_iter()
			.find(|&node| ui.text_content(node) == name)
			.unwrap_or_else(|| panic!("no card for {name}"));
		super::card_of(ui, head).unwrap()
	}

	fn rect(&mut self, name: &str) -> Rect {
		let card = self.card(name);
		self.app.ui.rect(card).raw()
	}

	fn view(&mut self) -> Rect {
		let canvas = self
			.app
			.ui
			.query_all(".sq-diagram.on .sq-dg-canvas")
			.unwrap()[0];
		self.app.ui.rect(canvas).raw()
	}

	/// Presses at `from`, moves to `to` and lets go.
	fn drag(&mut self, from: Vec2, to: Vec2) {
		let (button, pointer) = (PointerButton::Primary, Pointer::default());
		let mods = Modifiers::default();
		let Vec2 { x, y } = from;
		self.input(InputEvent::PointerMove { x, y, pointer, mods });
		self.input(InputEvent::PointerDown { x, y, button, clicks: 1, pointer, mods });
		let Vec2 { x, y } = to;
		self.input(InputEvent::PointerMove { x, y, pointer, mods });
		self.input(InputEvent::PointerUp { x, y, button, pointer, mods });
	}

	fn wheel(&mut self, at: Vec2, dx: f32, dy: f32, mods: Modifiers) {
		self.input(InputEvent::Wheel {
			x: at.x,
			y: at.y,
			dx,
			dy,
			precise: true,
			phase: ScrollPhase::Changed,
			momentum: ScrollPhase::None,
			mods,
		});
	}

	/// The table Browse shows, once a click opened one.
	fn opened(&self) -> Option<ObjectId> {
		let block = block_of(&self.app.session, self.id).unwrap();
		(block.area == Area::Browse).then(|| {
			block.project.browse_tabs[block.project.current_browse_tab]
				.table
				.clone()
		})
	}
}

#[track_caller]
fn near(a: f32, b: f32) {
	assert!((a - b).abs() < 1.0, "{a} is not {b}");
}

#[test]
fn a_dragged_card_follows_the_pointer_alone() {
	let mut c = Canvas::new();
	let (from, still) = (c.rect("members"), c.rect("teams"));
	c.drag(from.center(), from.center() + Vec2::new(60.0, 45.0));
	let to = c.rect("members");
	near(to.x, from.x + 60.0);
	near(to.y, from.y + 45.0);
	assert_eq!(c.rect("teams"), still);
	assert_eq!(c.opened(), None, "a drag opens nothing");
}

#[test]
fn overlapping_cards_answer_to_the_one_on_top() {
	let mut c = Canvas::new();
	let spot = c.rect("teams").center();
	let members = c.rect("members").center();
	c.drag(members, spot);
	let under = c.rect("members");

	c.drag(spot, spot + Vec2::new(0.0, 90.0));
	assert_eq!(c.rect("members"), under, "the card underneath stays");
	near(c.rect("teams").center().y, spot.y + 90.0);

	c.drag(spot + Vec2::new(0.0, 90.0), spot);
	c.drag(spot, spot);
	assert_eq!(c.opened(), Some(ObjectId::main("teams")));
}

#[test]
fn tabbing_to_a_card_out_of_sight_brings_it_into_view() {
	let mut c = Canvas::new();
	let view = c.view();
	c.drag(Vec2::new(view.x + 4.0, view.y + 4.0), Vec2::new(view.x + 4.0, view.y + 4.0));
	for _ in 0..5 {
		c.key(Key::Char('+'));
	}
	for name in ["members", "teams", "visits"] {
		c.key(Key::Tab);
		let card = c.rect(name);
		assert!(
			card.x >= view.x
				&& card.y >= view.y
				&& card.x + card.w <= view.x + view.w
				&& card.y + card.h <= view.y + view.h,
			"{name} at {card:?} is out of {view:?}"
		);
	}

	// The camera knows where it went: Fit centers, and clicks find cards.
	c.act(DiagramAct::Fit);
	let cards = ["members", "teams", "visits"].map(|name| c.rect(name));
	let left = cards.iter().map(|r| r.x).fold(f32::INFINITY, f32::min);
	let right = cards
		.iter()
		.map(|r| r.x + r.w)
		.fold(f32::NEG_INFINITY, f32::max);
	near(left - view.x, view.x + view.w - right);
	let at = c.rect("teams").center();
	c.drag(at, at);
	assert_eq!(c.opened(), Some(ObjectId::main("teams")));
}

#[test]
fn scrolling_pans_and_a_command_scroll_zooms_about_the_pointer() {
	let mut c = Canvas::new();
	let (view, from) = (c.view(), c.rect("teams"));
	let at = view.center();
	c.wheel(at, 30.0, 20.0, Modifiers::default());
	let panned = c.rect("teams");
	near(panned.x, from.x - 30.0);
	near(panned.y, from.y - 20.0);
	near(panned.w, from.w);

	c.wheel(at, 0.0, 25.0, Modifiers { shift: true, ..Modifiers::default() });
	let sideways = c.rect("teams");
	near(sideways.x, panned.x - 25.0);
	near(sideways.y, panned.y);

	let corner = Vec2::new(sideways.x, sideways.y);
	c.wheel(corner, 0.0, -40.0, Modifiers { primary: true, ..Modifiers::default() });
	let zoomed = c.rect("teams");
	assert!(zoomed.w > sideways.w * 1.1, "{} grew from {}", zoomed.w, sideways.w);
	near(zoomed.x, corner.x);
	near(zoomed.y, corner.y);
}

#[test]
fn a_schema_change_keeps_the_tables_where_they_were_dragged() {
	let mut c = Canvas::new();
	let from = c.rect("teams").center();
	c.drag(from, from + Vec2::new(70.0, 110.0));
	let before = ["members", "teams", "visits"].map(|name| c.rect(name));
	c.exec("CREATE TABLE zz(id INTEGER PRIMARY KEY);");
	c.settle();
	c.card("zz");
	assert_eq!(["members", "teams", "visits"].map(|name| c.rect(name)), before);
}
