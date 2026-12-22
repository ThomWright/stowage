//! Drawing an error with the lines of the config file it's about, in the style of rustc's errors.

use std::path::Path;

use annotate_snippets::{AnnotationKind, Level, Origin, Renderer, Snippet};
use anstyle::AnsiColor;

use super::{Place, Related};

/// Draws errors without colours.
pub(super) const PLAIN: Renderer = Renderer::plain();

/// Draws errors with ANSI colours. The `error` is the same red as in a report, rather than the
/// renderer's default, bright red.
pub(super) const COLOURED: Renderer = Renderer::styled().error(AnsiColor::Red.on_default().bold());

/// Draws an error with `message`, and the lines at `place` in `source`, the text of its config
/// file. Without a `place`, only the message and file are shown. Without a `path`, the file isn't
/// named.
pub(super) fn draw(
    message: &str,
    place: Option<&Place>,
    source: &str,
    path: Option<&Path>,
    renderer: &Renderer,
) -> String {
    let title = Level::ERROR.primary_title(message);
    let path = path.map(|path| path.display().to_string());
    let group = match (place, path) {
        (Some(Place { span, related }), path) => {
            let related = related.iter().map(|Related { span, label }| {
                AnnotationKind::Context.span(span.clone()).label(*label)
            });
            title.element(
                Snippet::source(source)
                    .path(path)
                    .annotation(AnnotationKind::Primary.span(span.clone()))
                    .annotations(related),
            )
        }
        (None, Some(path)) => title.element(Origin::path(path)),
        (None, None) => title.elements(std::iter::empty::<Origin<'_>>()),
    };
    renderer.render(&[group])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_without_a_place_still_names_its_file() {
        let path = Path::new("stowage.toml");
        insta::assert_snapshot!(draw("it's broken", None, "", Some(path), &PLAIN), @r#"
        error: it's broken
        --> stowage.toml
        "#);
    }
}
