//! Mermaid diagrams, drawn in the app's own colors.

use std::sync::LazyLock;
use std::time::Duration;

use merman::theme::{Appearance, ThemeCompiler, ThemeSelection};
use merman::{OperationControl, RenderOutput, RenderRequest, Renderer, SvgRequest};

/// A diagram with more text than this is not drawn.
const MOST: usize = 200_000;
/// Drawing one stops after this.
const PATIENCE: Duration = Duration::from_secs(10);

/// The colors and forms of `theme.json`; the diagram lies on whatever is behind it.
const LOOK: &[u8] = br##"{
  "schema_version": 2,
  "extends": "studio",
  "typography": { "sans": ["Segoe UI", "Noto Sans", "DejaVu Sans", "sans-serif"], "base_size_px": 14 },
  "form": { "radius": 6, "container_radius": 8, "elevation": "flat" },
  "appearances": {
    "dark": {
      "seed": { "canvas": "#000000", "surface": "#161616", "ink": "#F5F5F5", "accent": "#51A2FF" },
      "roles": {
        "surface.container": "#0B0B0B",
        "stroke.border": "#5C5C5C",
        "stroke.connector": "#A1A1A1",
        "text.muted": "#A1A1A1"
      }
    }
  }
}"##;

static THEME: LazyLock<Option<ThemeSelection>> = LazyLock::new(|| {
    let theme = ThemeCompiler::new()
        .compile_json(LOOK, Some(Appearance::Dark))
        .ok()?;
    Some(ThemeSelection::compiled(theme))
});

/// A data URL for the image viewer. The error is the text for the user.
pub(super) fn draw(source: &str) -> Result<String, String> {
    if source.len() > MOST {
        return Err("The diagram is too large.".to_owned());
    }
    // Merman's own drawing has no HTML in it, which the app could not show.
    let mut request = SvgRequest::default().with_auto_output_profile();
    if let Some(theme) = &*THEME {
        request = request.with_native_theme(theme.clone());
    }
    let control = OperationControl::new().with_deadline(PATIENCE);
    let answer = Renderer::new().render(RenderRequest::svg(source, control, request));
    match answer.map_err(|error| error.to_string())? {
        RenderOutput::Svg(Some(svg)) => Ok(super::as_url("image/svg+xml", svg.svg().as_bytes())),
        _ => Err("This is no Mermaid diagram.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use base64::prelude::BASE64_STANDARD;

    use super::*;

    #[test]
    fn a_diagram_becomes_an_image_and_nonsense_an_error() {
        let url = draw("flowchart LR\nA[Harbor] --> B{Free?}\nB -->|yes| C[Berth]").unwrap();
        let data = url.strip_prefix("data:image/svg+xml;base64,").unwrap();
        let svg = String::from_utf8(BASE64_STANDARD.decode(data).unwrap()).unwrap();
        assert!(svg.starts_with("<svg") && svg.contains("Harbor"));
        assert!(!svg.contains("foreignObject"));
        assert!(draw("flowchart LR\nA[Harbor --> ").is_err());
        assert!(draw("only words").is_err());
        assert_eq!(
            draw(&"x".repeat(MOST + 1)).unwrap_err(),
            "The diagram is too large."
        );
        assert!(THEME.is_some());
    }
}
