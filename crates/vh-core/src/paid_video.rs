//! Whether the paid video call has a model to run on. The refusal, the catalog, the doctor, the
//! plans and the help all take it from here, so that a later model is a change in one place.

/// When Google shut down the model that the paid call uses
/// (<https://ai.google.dev/gemini-api/docs/deprecations>). `None` for a model that is in service.
pub const VEO_SHUT_DOWN: Option<&str> = Some("22 October 2026");

/// Why Clipnic makes no paid video now, on one line. `None` while the model is in service.
pub fn why_off() -> Option<String> {
    VEO_SHUT_DOWN.map(|date| {
        format!(
            "Paid Veo video is switched off: Google shut its model down on {date}. Clipnic refuses \
             the call and nothing is charged."
        )
    })
}

/// The last step of every cost ladder: what to do when a shot needs generated motion.
pub fn generated_motion_step() -> String {
    match why_off() {
        Some(why) => format!(
            "Only when physical motion is essential, plan the shot offline for Google Flow and \
             import the clip that a person makes there or elsewhere. {why}"
        ),
        None => "A paid video call only when physical motion is essential, and only after a \
                 single-use spend approval."
            .to_owned(),
    }
}
