//! The sizes a page can have (`packages/shared/src/previewViewport.ts`).

use vanish_contracts::{
    PreviewAutomationResizeInput, PreviewAutomationResizeInputMode,
    PreviewAutomationResizeInputOrientation, PreviewViewportSetting, PreviewViewportSettingFill,
    PreviewViewportSettingFreeform, PreviewViewportSettingPreset,
    PreviewViewportSettingPresetPresetId as PresetId, lit,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Phone,
    Tablet,
}

/// The visible part of the page on a known device, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub id: PresetId,
    pub label: &'static str,
    pub category: Category,
    pub width: u64,
    pub height: u64,
}

const fn preset(
    id: PresetId,
    label: &'static str,
    category: Category,
    width: u64,
    height: u64,
) -> Preset {
    Preset {
        id,
        label,
        category,
        width,
        height,
    }
}

/// Chromium's own list (EmulatedDevices.ts), in the order of its developer tools.
pub const PRESETS: [Preset; 17] = [
    preset(PresetId::IphoneSe, "iPhone SE", Category::Phone, 375, 667),
    preset(PresetId::IphoneXr, "iPhone XR", Category::Phone, 414, 896),
    preset(
        PresetId::Iphone12Pro,
        "iPhone 12 Pro",
        Category::Phone,
        390,
        844,
    ),
    preset(
        PresetId::Iphone14ProMax,
        "iPhone 14 Pro Max",
        Category::Phone,
        430,
        932,
    ),
    preset(PresetId::Pixel7, "Pixel 7", Category::Phone, 412, 915),
    preset(
        PresetId::SamsungGalaxyS8Plus,
        "Samsung Galaxy S8+",
        Category::Phone,
        360,
        740,
    ),
    preset(
        PresetId::SamsungGalaxyS20Ultra,
        "Samsung Galaxy S20 Ultra",
        Category::Phone,
        412,
        915,
    ),
    preset(PresetId::IpadMini, "iPad Mini", Category::Tablet, 768, 1024),
    preset(PresetId::IpadAir, "iPad Air", Category::Tablet, 820, 1180),
    preset(PresetId::IpadPro, "iPad Pro", Category::Tablet, 1024, 1366),
    preset(
        PresetId::SurfacePro7,
        "Surface Pro 7",
        Category::Tablet,
        912,
        1368,
    ),
    preset(
        PresetId::SurfaceDuo,
        "Surface Duo",
        Category::Phone,
        540,
        720,
    ),
    preset(
        PresetId::GalaxyZFold5,
        "Galaxy Z Fold 5",
        Category::Phone,
        344,
        882,
    ),
    preset(
        PresetId::AsusZenbookFold,
        "Asus Zenbook Fold",
        Category::Tablet,
        853,
        1280,
    ),
    preset(
        PresetId::SamsungGalaxyA5171,
        "Samsung Galaxy A51/71",
        Category::Phone,
        412,
        914,
    ),
    preset(PresetId::NestHub, "Nest Hub", Category::Tablet, 1024, 600),
    preset(
        PresetId::NestHubMax,
        "Nest Hub Max",
        Category::Tablet,
        1280,
        800,
    ),
];

/// The steps of the page's zoom.
pub const ZOOM_FACTORS: [f64; 17] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0,
];

/// The page follows the size of who looks at it.
#[must_use]
pub fn fill() -> PreviewViewportSetting {
    PreviewViewportSetting::Fill(PreviewViewportSettingFill { tag: lit::Fill })
}

#[must_use]
pub fn freeform(width: u64, height: u64) -> PreviewViewportSetting {
    PreviewViewportSetting::Freeform(PreviewViewportSettingFreeform {
        tag: lit::Freeform,
        width,
        height,
    })
}

/// The size of a device, which may lie on its side.
#[must_use]
pub fn device(id: PresetId, width: u64, height: u64) -> PreviewViewportSetting {
    PreviewViewportSetting::Preset(PreviewViewportSettingPreset {
        tag: lit::Preset,
        width,
        height,
        preset_id: id,
    })
}

/// The fixed size of a setting; none when the page follows its viewer.
#[must_use]
pub fn size(setting: &PreviewViewportSetting) -> Option<(u64, u64)> {
    match setting {
        PreviewViewportSetting::Freeform(size) => Some((size.width, size.height)),
        PreviewViewportSetting::Preset(size) => Some((size.width, size.height)),
        _ => None,
    }
}

/// What an agent asked for; none when the parts do not say a size.
#[must_use]
pub fn resolve(input: &PreviewAutomationResizeInput) -> Option<PreviewViewportSetting> {
    use PreviewAutomationResizeInputMode as Mode;
    use PreviewAutomationResizeInputOrientation as Orientation;
    match (&input.mode, &input.preset) {
        (Mode::Fill, _) => Some(fill()),
        (Mode::Preset, Some(id)) => {
            // Two enums name the same devices; the stored one also knows some no longer offered.
            let id: PresetId = id.as_str().parse().ok()?;
            let preset = PRESETS.iter().find(|preset| preset.id == id)?;
            let upright = preset.height >= preset.width;
            let turned = match input.orientation {
                Some(Orientation::Landscape) => upright,
                Some(Orientation::Portrait) => !upright,
                _ => false,
            };
            let (width, height) = if turned {
                (preset.height, preset.width)
            } else {
                (preset.width, preset.height)
            };
            Some(PreviewViewportSetting::Preset(
                PreviewViewportSettingPreset {
                    tag: lit::Preset,
                    width,
                    height,
                    preset_id: preset.id,
                },
            ))
        }
        _ => Some(freeform(input.width?, input.height?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resized(input: serde_json::Value) -> Option<(u64, u64)> {
        let input: PreviewAutomationResizeInput = serde_json::from_value(input).unwrap();
        size(&resolve(&input).unwrap())
    }

    #[test]
    fn a_device_turns_as_asked() {
        let upright = serde_json::json!({ "mode": "preset", "preset": "pixel-7" });
        assert_eq!(resized(upright), Some((412, 915)));
        let turned = serde_json::json!({
            "mode": "preset", "preset": "pixel-7", "orientation": "landscape"
        });
        assert_eq!(resized(turned), Some((915, 412)));
        let stood = serde_json::json!({
            "mode": "preset", "preset": "nest-hub", "orientation": "portrait"
        });
        assert_eq!(resized(stood), Some((600, 1024)));
        assert_eq!(
            resized(serde_json::json!({ "mode": "freeform", "width": 500, "height": 400 })),
            Some((500, 400))
        );
        assert_eq!(resized(serde_json::json!({ "mode": "fill" })), None);
    }
}
