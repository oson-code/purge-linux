//! Everything else: four figures for what you can do about the space, over a
//! map where each group is a frame with its biggest folders inside, sized by
//! space and coloured by kind. Read only: nothing here moves a file.

use crate::state::{spawn_bg, state, Event};
use crate::ui::{self, button, clear, hbox, label, vbox};
use adw::prelude::*;
use gtk::gdk;
use purge_core::fsutil::format_size;
use purge_core::i18n::tr;
use purge_core::scan::everything::{measure, Bucket, Group};
use purge_core::treemap::{layout, Rect};
use std::cell::RefCell;
use std::rc::Rc;

type Hit = (Rect, usize, Option<usize>);

pub struct Everything {
    pub widget: gtk::Box,
    figures: gtk::Box,
    map: gtk::DrawingArea,
    status: gtk::Label,
    groups: Rc<RefCell<Vec<Group>>>,
    hits: Rc<RefCell<Vec<Hit>>>,
}

fn bucket_rgb(b: Bucket) -> (f64, f64, f64) {
    match b {
        Bucket::ManagedInApps => (0.298, 0.545, 0.839),
        Bucket::YourFiles => (0.878, 0.663, 0.231),
        Bucket::LeftAlone => (0.878, 0.478, 0.373),
        Bucket::ManagedBySystem => (0.612, 0.596, 0.565),
    }
}

impl Everything {
    pub fn new() -> Rc<Everything> {
        let widget = vbox(12);
        widget.set_margin_start(24);
        widget.set_margin_end(24);
        widget.set_margin_top(12);
        widget.set_margin_bottom(24);
        let head = hbox(12);
        let back = button(&tr("Overview"), &["flat"]);
        back.set_icon_name("go-previous-symbolic");
        back.connect_clicked(|_| state().emit(Event::Navigate("overview".into())));
        head.append(&back);
        let titles = vbox(2);
        titles.append(&label(&tr("Everything else"), &["page-title"]));
        let status = label(
            &tr("Read only. Nothing on this page moves a file."),
            &["callout"],
        );
        titles.append(&status);
        head.append(&titles);
        head.append(&ui::spacer());
        let refresh = button(&tr("Measure Again"), &[]);
        head.append(&refresh);
        widget.append(&head);
        let figures = hbox(12);
        figures.set_homogeneous(true);
        widget.append(&figures);
        let map = gtk::DrawingArea::new();
        map.set_vexpand(true);
        map.set_hexpand(true);
        map.set_content_height(420);
        widget.append(&map);
        let me = Rc::new(Everything {
            widget,
            figures,
            map,
            status,
            groups: Rc::new(RefCell::new(vec![])),
            hits: Rc::new(RefCell::new(vec![])),
        });
        {
            let groups = me.groups.clone();
            let hits = me.hits.clone();
            me.map.set_draw_func(move |area, cr, w, h| {
                let gs = groups.borrow();
                let mut hs = vec![];
                let vals: Vec<f64> = gs.iter().map(|g| g.size as f64).collect();
                let rects = layout(
                    &vals,
                    Rect {
                        x: 0.0,
                        y: 0.0,
                        w: w as f64,
                        h: h as f64,
                    },
                );
                for (gi, (g, r)) in gs.iter().zip(rects.iter()).enumerate() {
                    if r.w < 1.0 || r.h < 1.0 {
                        continue;
                    }
                    let (cr_, cg, cb) = bucket_rgb(g.bucket);
                    cr.set_source_rgb(cr_ * 0.75, cg * 0.75, cb * 0.75);
                    cr.rectangle(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0);
                    cr.fill().ok();
                    hs.push((*r, gi, None));
                    let header = if r.h > 40.0 && r.w > 60.0 { 18.0 } else { 0.0 };
                    let inner = Rect {
                        x: r.x + 3.0,
                        y: r.y + header + 2.0,
                        w: (r.w - 6.0).max(0.0),
                        h: (r.h - header - 5.0).max(0.0),
                    };
                    let tv: Vec<f64> = g.tiles.iter().map(|t| t.size as f64).collect();
                    for (ti, tr_) in layout(&tv, inner).iter().enumerate() {
                        if tr_.w < 2.0 || tr_.h < 2.0 {
                            continue;
                        }
                        cr.set_source_rgb(cr_, cg, cb);
                        cr.rectangle(tr_.x + 1.0, tr_.y + 1.0, tr_.w - 2.0, tr_.h - 2.0);
                        cr.fill().ok();
                        hs.push((*tr_, gi, Some(ti)));
                        if tr_.w > 70.0 && tr_.h > 22.0 {
                            cr.set_source_rgb(0.1, 0.1, 0.1);
                            cr.set_font_size(11.0);
                            cr.move_to(tr_.x + 6.0, tr_.y + 15.0);
                            let name = &g.tiles[ti].name;
                            let max = ((tr_.w - 10.0) / 6.5) as usize;
                            let shown: String = if name.chars().count() > max {
                                name.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
                            } else {
                                name.clone()
                            };
                            cr.show_text(&shown).ok();
                        }
                    }
                    if header > 0.0 {
                        cr.set_source_rgb(1.0, 1.0, 1.0);
                        cr.set_font_size(12.0);
                        cr.move_to(r.x + 6.0, r.y + 14.0);
                        let text = format!("{} · {}", g.name, format_size(g.size));
                        let max = ((r.w - 10.0) / 7.0) as usize;
                        let shown: String = if text.chars().count() > max {
                            text.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
                        } else {
                            text
                        };
                        cr.show_text(&shown).ok();
                    }
                }
                *hits.borrow_mut() = hs;
                let _ = area;
            });
        }
        me.map.set_has_tooltip(true);
        {
            let groups = me.groups.clone();
            let hits = me.hits.clone();
            me.map.connect_query_tooltip(move |_, x, y, _, tip| {
                let (x, y) = (x as f64, y as f64);
                let hs = hits.borrow();
                let gs = groups.borrow();
                let hit = hs
                    .iter()
                    .rev()
                    .find(|(r, _, _)| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h);
                if let Some((_, gi, ti)) = hit {
                    let g = &gs[*gi];
                    let text = match ti {
                        Some(t) => format!(
                            "{} · {}\n{}",
                            g.tiles[*t].name,
                            format_size(g.tiles[*t].size),
                            g.name
                        ),
                        None => format!("{} · {}", g.name, format_size(g.size)),
                    };
                    tip.set_text(Some(&text));
                    return true;
                }
                false
            });
        }
        {
            let click = gtk::GestureClick::new();
            let groups = me.groups.clone();
            let hits = me.hits.clone();
            let map = me.map.clone();
            click.connect_released(move |_, _, x, y| {
                let hs = hits.borrow();
                let gs = groups.borrow();
                let Some((_, gi, ti)) = hs
                    .iter()
                    .rev()
                    .find(|(r, _, _)| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)
                else {
                    return;
                };
                let g = gs[*gi].clone();
                let tile = ti.map(|t| g.tiles[t].clone());
                show_detail(&map, x, y, &g, tile);
            });
            me.map.add_controller(click);
        }
        {
            let m = Rc::downgrade(&me);
            refresh.connect_clicked(move |_| {
                if let Some(m) = m.upgrade() {
                    m.measure();
                }
            });
        }
        me
    }

    /// Measure when first shown.
    pub fn ensure(self: &Rc<Self>) {
        if self.groups.borrow().is_empty() {
            if let Some(g) = state().everything.borrow().clone() {
                *self.groups.borrow_mut() = g;
                self.render();
                return;
            }
            self.measure();
        }
    }

    pub fn measure(self: &Rc<Self>) {
        self.status
            .set_text(&tr("Measuring… this can take a minute."));
        let env = state().env.clone();
        let m = Rc::downgrade(self);
        spawn_bg(
            move || measure(&env),
            move |groups| {
                if let Some(m) = m.upgrade() {
                    *state().everything.borrow_mut() = Some(groups.clone());
                    *m.groups.borrow_mut() = groups;
                    m.status
                        .set_text(&tr("Read only. Nothing on this page moves a file."));
                    m.render();
                }
            },
        );
    }

    fn render(&self) {
        clear(&self.figures);
        let gs = self.groups.borrow();
        for b in Bucket::ALL {
            let size: u64 = gs.iter().filter(|g| g.bucket == b).map(|g| g.size).sum();
            let card = vbox(4);
            card.add_css_class("card-purge");
            let inner = vbox(4);
            inner.set_margin_start(14);
            inner.set_margin_end(14);
            inner.set_margin_top(12);
            inner.set_margin_bottom(12);
            let t = hbox(6);
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("legend-dot");
            dot.add_css_class(b.css());
            dot.set_valign(gtk::Align::Center);
            t.append(&dot);
            t.append(&label(&b.title(), &["callout"]));
            inner.append(&t);
            inner.append(&label(&format_size(size), &["display-small"]));
            card.append(&inner);
            self.figures.append(&card);
        }
        self.map.queue_draw();
    }
}

fn show_detail(
    map: &gtk::DrawingArea,
    x: f64,
    y: f64,
    g: &Group,
    tile: Option<purge_core::scan::everything::Tile>,
) {
    let pop = gtk::Popover::new();
    let bx = vbox(8);
    bx.set_margin_start(12);
    bx.set_margin_end(12);
    bx.set_margin_top(12);
    bx.set_margin_bottom(12);
    bx.set_width_request(300);
    let (name, size, path) = match &tile {
        Some(t) => (t.name.clone(), t.size, t.path.clone()),
        None => (g.name.clone(), g.size, g.path.clone()),
    };
    bx.append(&label(&name, &["headline"]));
    bx.append(&label(
        &format!("{} · {}", format_size(size), g.bucket.title()),
        &["metadata"],
    ));
    let ex = ui::wrap_label(&g.explanation, &["callout"]);
    ex.set_max_width_chars(44);
    bx.append(&ex);
    if let Some(p) = path {
        bx.append(&ui::wrap_label(
            &state().env.display(&p),
            &["mono", "secondary"],
        ));
        let b = button(&tr("Show in Files"), &[]);
        b.connect_clicked(move |_| ui::show_in_files(&p));
        bx.append(&b);
    }
    if let Some((text, uri)) = g.action.clone() {
        let b = button(&text, &[]);
        b.connect_clicked(move |_| ui::open_uri(&uri));
        bx.append(&b);
    }
    pop.set_child(Some(&bx));
    pop.set_parent(map);
    pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.connect_closed(|p| p.unparent());
    pop.popup();
}
