//! What is on the screen, as services for blind people read it.

use std::time::{Duration, Instant};

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use vanish_contracts::{DeviceElement, DeviceElements, DeviceError, DeviceErrorReason as Reason};
use vanish_device_wire::Size;

use crate::error::{failed, problem, with_details};
use crate::service::{Devices, Target};
use crate::settings::screen;

const MOST: usize = 500;
const LONGEST_LABEL: usize = 300;
/// How long it is asked again while an app opens: until its window has the focus there is no tree.
const OPENS_WITHIN: Duration = Duration::from_secs(15);

impl Devices {
    pub async fn elements(&self, device: &str) -> Result<DeviceElements, DeviceError> {
        let target = self.ready(device).await?;
        read(&target).await
    }
}

pub(crate) async fn read(target: &Target) -> Result<DeviceElements, DeviceError> {
    const WHAT: &str = "read the elements of the screen";
    let command = "uiautomator dump /dev/tty";
    let began = Instant::now();
    let text = loop {
        let output = target.adb.exec(&target.serial, command).await;
        let output = output.map_err(|error| failed(WHAT, &error))?;
        let text = String::from_utf8_lossy(&output).into_owned();
        if !text.contains("null root node") || began.elapsed() > OPENS_WITHIN {
            break text;
        }
    };
    // It waits until nothing moves: the screen may have turned meanwhile.
    let screen = screen(target).await;
    let Some(start) = text.find("<?xml") else {
        let message = if text.contains("idle state") {
            "The screen never stands still, so its elements cannot be read. Use a screenshot."
        } else {
            "The device did not tell the elements of its screen."
        };
        return Err(with_details(problem(Reason::Failed, message), &text));
    };
    // It says at the end where it wrote them.
    let end = text.rfind("</hierarchy>").map_or(text.len(), |at| at + 12);
    parse(&text[start..end.max(start)], screen?).map_err(|error| {
        with_details(
            problem(Reason::Failed, format!("Could not {WHAT}.")),
            &error.to_string(),
        )
    })
}

/// The tree is the one of the window in front, which a dialog's does not fill the screen.
fn parse(text: &str, screen: Size) -> Result<DeviceElements, quick_xml::Error> {
    let mut reader = Reader::from_str(text);
    let side = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
    let mut found = DeviceElements {
        width: side(screen.width),
        height: side(screen.height),
        elements: Vec::new(),
        cut: false,
    };
    loop {
        let node = match reader.read_event()? {
            Event::Start(node) | Event::Empty(node) if node.name().as_ref() == "node" => node,
            Event::Eof => return Ok(found),
            _ => continue,
        };
        let Some(element) = element(&node) else {
            continue;
        };
        let [_, _, width, height] = element.bounds;
        let says = element.label.is_some() || element.traits.iter().any(|name| name != "disabled");
        if !says || width <= 0 || height <= 0 {
            continue;
        }
        if found.elements.len() == MOST {
            found.cut = true;
            return Ok(found);
        }
        found.elements.push(element);
    }
}

fn element(node: &BytesStart) -> Option<DeviceElement> {
    let value = |name: &str| {
        let value = node.try_get_attribute(name).ok()??;
        let value = value.normalized_value(XmlVersion::Implicit1_0).ok()?;
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    let is = |name: &str| value(name).as_deref() == Some("true");
    let kind = value("class")?;
    let label = value("text")
        .or_else(|| value("content-desc"))
        .or_else(|| value("hint"))
        .map(|label| match label.char_indices().nth(LONGEST_LABEL) {
            Some((end, _)) => format!("{}…", &label[..end]),
            None => label,
        });
    let traits = [
        ("clickable", is("clickable")),
        ("editable", kind.ends_with("EditText")),
        ("scrollable", is("scrollable")),
        ("checked", is("checked")),
        ("selected", is("selected")),
        ("focused", is("focused")),
        ("disabled", value("enabled").as_deref() == Some("false")),
        ("password", is("password")),
    ];
    Some(DeviceElement {
        bounds: bounds(&value("bounds")?)?,
        kind: kind.rsplit('.').next().unwrap_or(&kind).to_owned(),
        label,
        id: value("resource-id").map(|id| id.rsplit('/').next().unwrap_or(&id).to_owned()),
        traits: traits
            .iter()
            .filter(|(_, has)| *has)
            .map(|(name, _)| (*name).to_owned())
            .collect(),
    })
}

/// Reads "[left,top][right,bottom]".
fn bounds(text: &str) -> Option<[i32; 4]> {
    let mut numbers = text
        .split(['[', ']', ','])
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<i32>().ok());
    let (left, top) = (numbers.next()??, numbers.next()??);
    let (right, bottom) = (numbers.next()??, numbers.next()??);
    Some([left, top, right - left, bottom - top])
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_what_says_or_does_something_is_listed() {
        let node = |attributes: &str, inside: &str| {
            format!("<node index=\"0\" enabled=\"true\" {attributes}>{inside}</node>")
        };
        let frame = "class=\"android.widget.FrameLayout\" text=\"\" bounds=\"[0,0][1080,2400]\"";
        let button = "class=\"android.widget.Button\" text=\"Save &amp; close\" clickable=\"true\" resource-id=\"org.x:id/save\" bounds=\"[40,100][240,200]\"";
        let field = "class=\"android.widget.EditText\" text=\"\" content-desc=\"Name\" password=\"true\" bounds=\"[0,300][1080,400]\"";
        let hidden = "class=\"android.widget.Button\" text=\"Gone\" clickable=\"true\" bounds=\"[0,0][0,0]\"";
        let inside = [button, field, hidden].map(|one| node(one, "")).concat();
        let text = format!(
            "<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation=\"0\">{}</hierarchy>",
            node(frame, &inside)
        );
        let screen = Size {
            width: 1080,
            height: 2400,
        };
        let read = parse(&text, screen).unwrap();
        assert!(!read.cut);
        let traits = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        assert_eq!(
            read.elements,
            [
                DeviceElement {
                    kind: "Button".to_owned(),
                    label: Some("Save & close".to_owned()),
                    id: Some("save".to_owned()),
                    bounds: [40, 100, 200, 100],
                    traits: traits(&["clickable"]),
                },
                DeviceElement {
                    kind: "EditText".to_owned(),
                    label: Some("Name".to_owned()),
                    id: None,
                    bounds: [0, 300, 1080, 100],
                    traits: traits(&["editable", "password"]),
                },
            ]
        );
        assert!(
            parse(
                &text.replace(&node(hidden, ""), &node(button, "").repeat(600)),
                screen
            )
            .unwrap()
            .cut
        );
    }
}
