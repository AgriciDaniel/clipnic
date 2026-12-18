//! Rebuild the share images from the eight approved screenshots with `ImageMagick` 7.
use std::{path::Path, process::Command};

pub(super) fn render(dir: &Path) {
    let mut preview = Command::new("magick");
    preview.current_dir(dir).args([
        "-size","1280x640","gradient:#121624-#0b0c0e",
        "-font","Liberation-Sans","-pointsize","16","-fill","#bdc5d4",
        "-draw","text 56,182 'DESKTOP APP  ·  MCP 2.0'",
        "-font","Liberation-Sans-Bold","-pointsize","76","-fill","white",
        "-draw","text 53,280 'Clipnic'",
        "-font","Liberation-Sans","-pointsize","24","-fill","#c5cdda",
        "-draw","text 56,335 'AI video studio you direct' text 56,369 'in plain words.'",
        "-fill","#949faf","-pointsize","17",
        "-draw","text 56,448 '23 AI specialists  ·  Visual timeline' text 56,476 'Transcript cuts  ·  Final Check  ·  1080p'",
        "(", "hero.png", "-resize","700x438", "-bordercolor","#30333b","-border","1",")",
        "-geometry","+550+100","-composite","-depth","8","-strip","social-preview.png"
    ]);
    assert!(preview.status().expect("ImageMagick 7").success());
    let mut sheet = Command::new("magick");
    sheet.current_dir(dir).args([
        "-size",
        "1944x1332",
        "xc:#101114",
        "-font",
        "Liberation-Sans",
        "-pointsize",
        "16",
        "-fill",
        "#c5cdda",
    ]);
    for (index, (file, caption)) in [
        ("hero", "New video dashboard"),
        ("agent-conversation", "AI team working"),
        ("ai-team", "23 AI specialists"),
        ("studio", "Filmstrip, waveform, captions, transcript"),
        ("final-check", "Shot-level findings"),
        ("export", "Export presets and captions"),
        ("workflows", "Studio workflows"),
        ("command-palette", "Command palette"),
        ("social-preview", "Social preview"),
    ]
    .into_iter()
    .enumerate()
    {
        let x = index % 3 * 648 + 20;
        let y = index / 3 * 444 + 16;
        sheet.args([
            "(",
            &format!("{file}.png"),
            "-resize",
            "608x380",
            "-background",
            "#101114",
            "-gravity",
            "center",
            "-extent",
            "608x380",
            ")",
            "-gravity",
            "northwest",
            "-geometry",
            &format!("+{x}+{y}"),
            "-composite",
            "-draw",
            &format!("text {x},{} '{file}.png  ·  {caption}'", y + 406),
        ]);
    }
    assert!(
        sheet
            .args(["-depth","8","-strip", "CONTACT.png"])
            .status()
            .expect("ImageMagick 7")
            .success()
    );
}
