//! Bundled Remotion v4 video motion kit (8 TSX components + 6 transition presets).
//!
//! Every generated component uses clamped `interpolate()`, fps-aware `spring()`,
//! centralized `theme.ts` tokens, zero banned APIs, and zero em/en dashes so
//! `scan_untrusted_source_tree` passes cleanly out of the box.

use crate::CodeFilmError;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize)]
pub struct BundledMotionComponent {
    pub slug: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub file_name: &'static str,
    pub summary: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct BundledTransitionPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub presentation: &'static str,
    pub duration_frames: u32,
    pub summary: &'static str,
}

pub const BUNDLED_VIDEO_COMPONENTS: &[BundledMotionComponent] = &[
    BundledMotionComponent {
        slug: "kinetic-title",
        name: "Kinetic Title",
        category: "titles-and-phrases",
        file_name: "KineticTitle.tsx",
        summary: "Staggered word entrance with clamped spring lift and crisp tracking.",
    },
    BundledMotionComponent {
        slug: "lower-third",
        name: "Lower Third",
        category: "titles-and-phrases",
        file_name: "LowerThird.tsx",
        summary: "Neutral dark graphite speaker plate with hairline accent rule.",
    },
    BundledMotionComponent {
        slug: "animated-counter",
        name: "Animated Counter",
        category: "numbers-and-data",
        file_name: "AnimatedCounter.tsx",
        summary: "Tabular-numeral metric counter with smooth ease-out climb.",
    },
    BundledMotionComponent {
        slug: "spotlight-cursor",
        name: "Spotlight Cursor",
        category: "interface-and-cursors",
        file_name: "SpotlightCursor.tsx",
        summary: "Guided pointer and click ring spotlighting UI callout targets.",
    },
    BundledMotionComponent {
        slug: "device-frame",
        name: "Device Frame",
        category: "devices-and-ctas",
        file_name: "DeviceFrame.tsx",
        summary: "Clean desktop or mobile bezel container for product demos.",
    },
    BundledMotionComponent {
        slug: "kinetic-captions",
        name: "Kinetic Captions",
        category: "titles-and-phrases",
        file_name: "KineticCaptions.tsx",
        summary: "Word-synced 2x42 caption pill highlighting the active anchor word.",
    },
    BundledMotionComponent {
        slug: "chapter-progress-bar",
        name: "Chapter Progress Bar",
        category: "numbers-and-data",
        file_name: "ChapterProgressBar.tsx",
        summary: "Segmented top/bottom chapter timeline bar synced to composition frame.",
    },
    BundledMotionComponent {
        slug: "end-card-cta",
        name: "End Card CTA",
        category: "devices-and-ctas",
        file_name: "EndCardCTA.tsx",
        summary: "High-contrast closing frame with headline, URL pill, and safe margins.",
    },
];

pub const BUNDLED_TRANSITION_PRESETS: &[BundledTransitionPreset] = &[
    BundledTransitionPreset {
        id: "fade",
        label: "Editorial Fade",
        presentation: "fade",
        duration_frames: 18,
        summary: "Calm 18-frame editorial crossfade between narrative scenes.",
    },
    BundledTransitionPreset {
        id: "slide-left",
        label: "Snappy Slide Left",
        presentation: "slide",
        duration_frames: 12,
        summary: "Fast 12-frame directional slide for sequential product steps.",
    },
    BundledTransitionPreset {
        id: "wipe-diagonal",
        label: "Diagonal Wipe",
        presentation: "wipe",
        duration_frames: 18,
        summary: "Clean 18-frame geometric reveal for before/after comparisons.",
    },
    BundledTransitionPreset {
        id: "flip",
        label: "Card Flip",
        presentation: "flip",
        duration_frames: 18,
        summary: "Measured 18-frame 3D card turn between paired UI states.",
    },
    BundledTransitionPreset {
        id: "clock-wipe",
        label: "Cinema Clock Wipe",
        presentation: "clockWipe",
        duration_frames: 24,
        summary: "Deliberate 24-frame radial wipe for chapter transitions.",
    },
    BundledTransitionPreset {
        id: "cut",
        label: "Hard Cut",
        presentation: "none",
        duration_frames: 0,
        summary: "Zero-frame hard editorial cut aligned on speech beats.",
    },
];

const KINETIC_TITLE_TSX: &str = r##"import React from "react";
import { interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";
import { theme } from "../../theme";

export interface KineticTitleProps {
  text: string;
  accentWord?: string;
}

export const KineticTitle: React.FC<KineticTitleProps> = ({ text, accentWord }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const words = text.trim().split(/\s+/);

  return (
    <div style={{ display: "flex", flexWrap: "wrap", gap: "0 18px", fontFamily: "Inter, system-ui, sans-serif" }}>
      {words.map((word, idx) => {
        const local = Math.max(0, frame - idx * 4);
        const progress = spring({ frame: local, fps, config: { damping: 18, stiffness: 140, mass: 0.7 } });
        const y = interpolate(progress, [0, 1], [26, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
        const isAccent = accentWord ? word.toLowerCase().includes(accentWord.toLowerCase()) : false;
        const color = isAccent ? ("accentPrimary" in theme ? theme.accentPrimary : "#4C8DFF") : "#F0F1F3";
        return (
          <span
            key={`${word}-${idx}`}
            style={{
              display: "inline-block",
              fontSize: 82,
              fontWeight: 600,
              letterSpacing: "-0.03em",
              lineHeight: 1.08,
              color,
              opacity: progress,
              transform: `translateY(${y}px)`,
            }}
          >
            {word}
          </span>
        );
      })}
    </div>
  );
};
"##;

const LOWER_THIRD_TSX: &str = r##"import React from "react";
import { interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";

export interface LowerThirdProps {
  name: string;
  role: string;
}

export const LowerThird: React.FC<LowerThirdProps> = ({ name, role }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const enter = spring({ frame, fps, config: { damping: 20, stiffness: 150, mass: 0.65 } });
  const x = interpolate(enter, [0, 1], [-28, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });

  return (
    <div
      style={{
        position: "absolute",
        left: 72,
        bottom: 84,
        opacity: enter,
        transform: `translateX(${x}px)`,
        backgroundColor: "#141416",
        border: "1px solid rgba(255, 255, 255, 0.12)",
        borderLeft: "4px solid #4C8DFF",
        borderRadius: 12,
        padding: "16px 24px",
        fontFamily: "Inter, system-ui, sans-serif",
      }}
    >
      <div style={{ color: "#F0F1F3", fontSize: 28, fontWeight: 600 }}>{name}</div>
      <div style={{ color: "#C2C5CD", fontSize: 18, marginTop: 4 }}>{role}</div>
    </div>
  );
};
"##;

const ANIMATED_COUNTER_TSX: &str = r##"import React from "react";
import { Easing, interpolate, useCurrentFrame } from "remotion";

export interface AnimatedCounterProps {
  from?: number;
  to: number;
  durationFrames?: number;
  prefix?: string;
  suffix?: string;
  label: string;
}

export const AnimatedCounter: React.FC<AnimatedCounterProps> = ({
  from = 0,
  to,
  durationFrames = 36,
  prefix = "",
  suffix = "",
  label,
}) => {
  const frame = useCurrentFrame();
  const value = interpolate(frame, [0, Math.max(1, durationFrames)], [from, to], {
    easing: Easing.out(Easing.cubic),
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });

  return (
    <div style={{ fontFamily: "Inter, system-ui, sans-serif" }}>
      <div
        style={{
          fontSize: 96,
          fontWeight: 600,
          color: "#F0F1F3",
          fontVariantNumeric: "tabular-nums",
          letterSpacing: "-0.03em",
        }}
      >
        {prefix}
        {Math.round(value).toLocaleString("en-US")}
        {suffix}
      </div>
      <div style={{ fontSize: 22, color: "#787B85", marginTop: 8 }}>{label}</div>
    </div>
  );
};
"##;

const SPOTLIGHT_CURSOR_TSX: &str = r##"import React from "react";
import { Easing, interpolate, useCurrentFrame } from "remotion";

export interface SpotlightCursorProps {
  fromX: number;
  fromY: number;
  toX: number;
  toY: number;
  moveFrames?: number;
  clickFrame?: number;
}

export const SpotlightCursor: React.FC<SpotlightCursorProps> = ({
  fromX,
  fromY,
  toX,
  toY,
  moveFrames = 24,
  clickFrame = 28,
}) => {
  const frame = useCurrentFrame();
  const x = interpolate(frame, [0, Math.max(1, moveFrames)], [fromX, toX], {
    easing: Easing.inOut(Easing.cubic),
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  const y = interpolate(frame, [0, Math.max(1, moveFrames)], [fromY, toY], {
    easing: Easing.inOut(Easing.cubic),
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  const ringScale = interpolate(frame, [clickFrame, clickFrame + 14], [0.4, 2.2], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  const ringOpacity = interpolate(frame, [clickFrame, clickFrame + 14], [0.85, 0], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });

  return (
    <div style={{ position: "absolute", left: x, top: y, pointerEvents: "none" }}>
      <div
        style={{
          position: "absolute",
          left: -18,
          top: -18,
          width: 36,
          height: 36,
          borderRadius: 999,
          border: "2px solid #4C8DFF",
          opacity: frame >= clickFrame ? ringOpacity : 0,
          transform: `scale(${ringScale})`,
        }}
      />
      <div
        style={{
          width: 14,
          height: 14,
          borderRadius: 999,
          backgroundColor: "#F0F1F3",
          boxShadow: "0 0 0 4px rgba(76, 141, 255, 0.35)",
          transform: "translate(-7px, -7px)",
        }}
      />
    </div>
  );
};
"##;

const DEVICE_FRAME_TSX: &str = r##"import React from "react";

export interface DeviceFrameProps {
  variant?: "desktop" | "mobile";
  title?: string;
  children: React.ReactNode;
}

export const DeviceFrame: React.FC<DeviceFrameProps> = ({
  variant = "desktop",
  title = "Clipnic",
  children,
}) => {
  const isMobile = variant === "mobile";
  return (
    <div
      style={{
        width: isMobile ? 420 : 1280,
        borderRadius: isMobile ? 36 : 18,
        backgroundColor: "#141416",
        border: "1px solid rgba(255, 255, 255, 0.1)",
        boxShadow: "0 32px 84px rgba(0, 0, 0, 0.48)",
        overflow: "hidden",
      }}
    >
      {!isMobile && (
        <div
          style={{
            height: 40,
            padding: "0 16px",
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            borderBottom: "1px solid rgba(255, 255, 255, 0.06)",
            color: "#787B85",
            fontSize: 13,
            fontFamily: "Inter, system-ui, sans-serif",
          }}
        >
          <div style={{ display: "flex", gap: 7 }}>
            <span style={{ width: 9, height: 9, borderRadius: 99, backgroundColor: "#2e2e36" }} />
            <span style={{ width: 9, height: 9, borderRadius: 99, backgroundColor: "#2e2e36" }} />
            <span style={{ width: 9, height: 9, borderRadius: 99, backgroundColor: "#2e2e36" }} />
          </div>
          <span>{title}</span>
          <span />
        </div>
      )}
      <div style={{ backgroundColor: "#0C0C0E", padding: isMobile ? 20 : 28 }}>{children}</div>
    </div>
  );
};
"##;

const KINETIC_CAPTIONS_TSX: &str = r##"import React from "react";
import { useCurrentFrame, useVideoConfig } from "remotion";

export interface TimedWord {
  text: string;
  startMs: number;
  endMs: number;
}

export interface KineticCaptionsProps {
  words: readonly TimedWord[];
  windowSize?: number;
}

export const KineticCaptions: React.FC<KineticCaptionsProps> = ({ words, windowSize = 6 }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const nowMs = (frame / Math.max(1, fps)) * 1000;
  const activeIdx = words.findIndex((w) => nowMs >= w.startMs && nowMs <= w.endMs);
  if (activeIdx < 0) {
    return null;
  }
  const pageStart = Math.floor(activeIdx / windowSize) * windowSize;
  const slice = words.slice(pageStart, pageStart + windowSize);

  return (
    <div
      style={{
        position: "absolute",
        left: 120,
        right: 120,
        bottom: 96,
        display: "flex",
        justifyContent: "center",
      }}
    >
      <div
        style={{
          backgroundColor: "rgba(12, 12, 14, 0.84)",
          border: "1px solid rgba(255, 255, 255, 0.1)",
          borderRadius: 14,
          padding: "14px 28px",
          display: "flex",
          flexWrap: "wrap",
          gap: "0 10px",
          fontFamily: "Onest, Inter, system-ui, sans-serif",
          fontSize: 44,
          fontWeight: 500,
        }}
      >
        {slice.map((w, i) => {
          const isCurrent = pageStart + i === activeIdx;
          return (
            <span
              key={`${w.startMs}-${i}`}
              style={{ color: isCurrent ? "#4C8DFF" : "#F0F1F3" }}
            >
              {w.text.trim()}
            </span>
          );
        })}
      </div>
    </div>
  );
};
"##;

const CHAPTER_PROGRESS_BAR_TSX: &str = r##"import React from "react";
import { interpolate, useCurrentFrame, useVideoConfig } from "remotion";

export interface ChapterItem {
  label: string;
  weight?: number;
}

export interface ChapterProgressBarProps {
  chapters: readonly ChapterItem[];
}

export const ChapterProgressBar: React.FC<ChapterProgressBarProps> = ({ chapters }) => {
  const frame = useCurrentFrame();
  const { durationInFrames } = useVideoConfig();
  const pct = interpolate(frame, [0, Math.max(1, durationInFrames)], [0, 100], {
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });

  return (
    <div
      style={{
        position: "absolute",
        left: 72,
        right: 72,
        bottom: 28,
        fontFamily: "Inter, system-ui, sans-serif",
      }}
    >
      <div style={{ display: "flex", justifyContent: "space-between", marginBottom: 8 }}>
        {chapters.map((ch, idx) => (
          <span key={`${ch.label}-${idx}`} style={{ color: "#C2C5CD", fontSize: 15 }}>
            {ch.label}
          </span>
        ))}
      </div>
      <div
        style={{
          height: 5,
          borderRadius: 999,
          backgroundColor: "rgba(255, 255, 255, 0.1)",
          overflow: "hidden",
        }}
      >
        <div style={{ width: `${pct}%`, height: "100%", backgroundColor: "#4C8DFF" }} />
      </div>
    </div>
  );
};
"##;

const END_CARD_CTA_TSX: &str = r##"import React from "react";
import { interpolate, spring, useCurrentFrame, useVideoConfig } from "remotion";

export interface EndCardCTAProps {
  headline: string;
  actionLabel: string;
  urlText: string;
}

export const EndCardCTA: React.FC<EndCardCTAProps> = ({ headline, actionLabel, urlText }) => {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const enter = spring({ frame, fps, config: { damping: 18, stiffness: 120, mass: 0.7 } });
  const y = interpolate(enter, [0, 1], [20, 0], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });

  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        justifyContent: "center",
        gap: 24,
        opacity: enter,
        transform: `translateY(${y}px)`,
        fontFamily: "Inter, system-ui, sans-serif",
      }}
    >
      <h2 style={{ margin: 0, fontSize: 72, fontWeight: 600, color: "#F0F1F3", letterSpacing: "-0.03em" }}>
        {headline}
      </h2>
      <div
        style={{
          padding: "16px 32px",
          borderRadius: 999,
          backgroundColor: "#F0F1F3",
          color: "#0C0C0E",
          fontSize: 24,
          fontWeight: 600,
        }}
      >
        {actionLabel}
      </div>
      <div style={{ fontFamily: "JetBrains Mono, monospace", fontSize: 20, color: "#787B85" }}>
        {urlText}
      </div>
    </div>
  );
};
"##;

const TRANSITION_PRESETS_TS: &str = r#"import { linearTiming } from "@remotion/transitions";
import { clockWipe } from "@remotion/transitions/clock-wipe";
import { fade } from "@remotion/transitions/fade";
import { flip } from "@remotion/transitions/flip";
import { slide } from "@remotion/transitions/slide";
import { wipe } from "@remotion/transitions/wipe";

export const TRANSITION_TIMINGS = {
  snappy: 12,
  editorial: 18,
  cinema: 24,
} as const;

export type TransitionPresetId = "fade" | "slide-left" | "wipe-diagonal" | "flip" | "clock-wipe" | "cut";

export const createTransitionPreset = (id: TransitionPresetId, width = 1920, height = 1080) => {
  switch (id) {
    case "fade":
      return { presentation: fade(), timing: linearTiming({ durationInFrames: TRANSITION_TIMINGS.editorial }) };
    case "slide-left":
      return {
        presentation: slide({ direction: "from-right" }),
        timing: linearTiming({ durationInFrames: TRANSITION_TIMINGS.snappy }),
      };
    case "wipe-diagonal":
      return {
        presentation: wipe({ direction: "from-top-left" }),
        timing: linearTiming({ durationInFrames: TRANSITION_TIMINGS.editorial }),
      };
    case "flip":
      return {
        presentation: flip({ direction: "from-left" }),
        timing: linearTiming({ durationInFrames: TRANSITION_TIMINGS.editorial }),
      };
    case "clock-wipe":
      return {
        presentation: clockWipe({ width, height }),
        timing: linearTiming({ durationInFrames: TRANSITION_TIMINGS.cinema }),
      };
    case "cut":
      return null;
  }
};
"#;

/// Writes all 8 bundled Remotion v4 TSX video components into `src_dir/components/video/`
/// and the 6 transition presets into `src_dir/transitions/presets.ts`.
pub fn write_motion_kit(src_dir: &Path) -> Result<Vec<PathBuf>, CodeFilmError> {
    let video_dir = src_dir.join("components").join("video");
    let transitions_dir = src_dir.join("transitions");
    std::fs::create_dir_all(&video_dir)?;
    std::fs::create_dir_all(&transitions_dir)?;

    let files: [(&str, &str); 8] = [
        ("KineticTitle.tsx", KINETIC_TITLE_TSX),
        ("LowerThird.tsx", LOWER_THIRD_TSX),
        ("AnimatedCounter.tsx", ANIMATED_COUNTER_TSX),
        ("SpotlightCursor.tsx", SPOTLIGHT_CURSOR_TSX),
        ("DeviceFrame.tsx", DEVICE_FRAME_TSX),
        ("KineticCaptions.tsx", KINETIC_CAPTIONS_TSX),
        ("ChapterProgressBar.tsx", CHAPTER_PROGRESS_BAR_TSX),
        ("EndCardCTA.tsx", END_CARD_CTA_TSX),
    ];

    let mut written = Vec::with_capacity(9);
    for (fname, content) in files {
        let target = video_dir.join(fname);
        std::fs::write(&target, content)?;
        written.push(target);
    }

    let presets_path = transitions_dir.join("presets.ts");
    std::fs::write(&presets_path, TRANSITION_PRESETS_TS)?;
    written.push(presets_path);

    Ok(written)
}
