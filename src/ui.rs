//! Terminal panel (ratatui). Draws a fixed block of rows: a new server updates the
//! rows in place, nothing is ever appended.

use std::path::Path;

use ratatui::Frame;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::app::{App, Tone};

const LABELS: [&str; 7] = ["Status  ", "Server  ", "Location", "Distance", "Ping    ", "Event   ", "Info    "];

fn color(t: Tone) -> Color {
    match t {
        Tone::White => Color::White,
        Tone::Gray => Color::DarkGray,
        Tone::Cyan => Color::Cyan,
        Tone::Green => Color::Green,
        Tone::Yellow => Color::Yellow,
        Tone::DarkYellow => Color::Rgb(235, 165, 50),
        Tone::Red => Color::Red,
        Tone::Magenta => Color::Magenta,
    }
}

pub fn draw(frame: &mut Frame, app: &App, debug_log: Option<&Path>) {
    let mut lines = vec![
        Line::styled(
            "=== Rocket League server: location + live ping ===",
            Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        ),
        Line::raw(""),
    ];
    for (label, row) in LABELS.iter().zip(app.rows.iter()) {
        lines.push(Line::from(vec![
            Span::styled(format!("{label} : "), Style::default().fg(Color::Cyan)),
            Span::styled(row.text.clone(), Style::default().fg(color(row.tone))),
        ]));
    }
    lines.push(Line::raw(""));
    if app.uses_osm() {
        lines.push(Line::styled("Place name © OpenStreetMap contributors (ODbL)", Style::default().fg(Color::DarkGray)));
    }
    if let Some(p) = debug_log {
        lines.push(Line::styled(format!("Debug log: {}", p.display()), Style::default().fg(Color::DarkGray)));
    }
    // No wrapping: long rows are clipped at the window edge, like the prototype.
    frame.render_widget(Paragraph::new(lines), frame.area());
}
