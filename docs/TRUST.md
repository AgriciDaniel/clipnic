# What Clipnic trusts, checks and does not cover

Every line names the code or test behind it as `file` or `file::name`. The test
`crates/vh-core/tests/trust_page.rs` fails when one of those names disappears.

## Trusted without a check

- FFmpeg and FFprobe decode media safely. They run on local files only (`crates/vh-media/src/lib.rs::reject_url_or_symlink`), with a time limit, but outside the sandbox.
- Bubblewrap or Podman keeps project code away from the network and your files (`crates/vh-codefilm/src/sandbox.rs::sandboxed_command`).
- Whoever can write to the vault as your user can also edit the ledger and the project files. File permissions are the only guard there (`crates/vh-ledger/src/lib.rs::authorize_and_consume` believes the ledger).
- A click in the Clipnic window is you (`crates/vh-app/src/state.rs::decide_approval`).

## Checked by the code

- Only the Clipnic window can grant an approval, and each one works once: `crates/vh-ledger/tests/human_approval.rs::agent_channel_cannot_grant_approval`, `crates/vh-mcp/tests/human_gate.rs::h1_mcp_decide_cannot_grant_even_with_server_signed_token`.
- A paid Veo call sends exactly the request the approval was made for. An edited shot needs a new approval: `crates/vh-cli/tests/flow_spend.rs::editing_any_paid_field_after_approval_needs_a_new_approval`.
- Clipnic refuses the paid Veo call before it uses the approval, because Google shut the model down on 22 October 2026: `crates/vh-cli/tests/flow_spend.rs::a_model_that_google_shut_down_is_refused_before_paying`. A request to approve such a call is refused too: `crates/vh-cli/tests/flow_spend.rs::a_shut_down_model_cannot_be_put_up_for_approval`. The capability catalog lists the call as unavailable and never recommends it: `crates/vh-ledger/src/capability_routing.rs::the_catalog_never_offers_a_paid_video_model_that_is_shut_down`.
- A paid call does not start when its output already exists or its folder cannot be written, and what arrives is kept when it cannot be published: `crates/vh-cli/tests/flow_spend.rs::what_would_waste_the_payment_is_refused_before_paying`, `crates/vh-cli/tests/flow_spend.rs::an_existing_output_is_refused_before_paying`, `crates/vh-cli/tests/flow_spend.rs::a_paid_video_is_kept_when_it_cannot_be_published`.
- The card of a waiting Flow spend request shows the length, format and prompt that the approval is bound to, says how much of a long prompt is cut, and says so when the shot changed or cannot be read: `crates/vh-app/src/state.rs::spend_card_shows_the_prompt_it_would_pay_for`.
- A paid call is on record in the project before it is sent, survives Clipnic being killed, and is not reported as done until its video is here: `crates/vh-cli/tests/flow_spend.rs::a_paid_operation_survives_clipnic_being_killed_during_the_call`, `crates/vh-app/src/state.rs::the_card_of_a_paid_shot_says_whether_the_video_is_here`.
- Fetching a paid video costs nothing, sends the key only to Google's API hosts, and a shot whose paid video can still arrive is not paid for again: `crates/vh-cli/tests/flow_spend.rs::a_paid_operation_is_recorded_and_its_video_fetched_for_free`.
- The record of a paid call can be edited by anything that can write to the project. An edited one cannot make Clipnic move or delete another file: `crates/vh-cli/tests/flow_spend.rs::an_edited_record_cannot_touch_other_files`.
- Known invisible and reordering characters are refused in the target and cost of an approval, and a spend request states a cost: `crates/vh-ledger/tests/approval_limits.rs::card_text_cannot_hide_or_reorder_itself`, `crates/vh-mcp/tests/human_gate.rs::spend_requests_must_state_a_cost`.
- Remotion previews and renders and FFrames renders over MCP need an approval, and every media action is listed with its reason: `crates/vh-mcp/tests/media_tool_limits.rs::every_media_action_is_decided_and_the_gate_holds`.
- Only listed source files start programs, open sockets or run `curl` or `npx`: `crates/vh-core/tests/module_limits.rs`.
- A render is refused when FFmpeg reports an error while reading it, or when it ends early. This was tested with FFmpeg 6.1, 7.1 and 9.0: `crates/vh-media/tests/decode_verdict.rs::a_damaged_or_cut_short_render_is_refused`.
- Publishing a file never replaces another one: `crates/vh-media/tests/gap_attack_promote_noclobber.rs`.
- Archive downloads come from listed hosts, also after a redirect: `crates/vh-media/src/open_archive.rs::validates_redirect_hops_and_relative_resolution`.
- The HTTP transport of the MCP server does not start without a token: `crates/vh-mcp/tests/http_auth_default.rs::m2_http_transport_refuses_to_start_without_a_token`.

## Not covered

- A paid call needs 1 GiB free on the drive when it starts. Space that other programs use up during the call is not noticed (`crates/vh-codefilm/src/flow.rs::check_before_paying`). On macOS the free space cannot be read, so no paid call starts there (`crates/vh-media/src/qc.rs::check_free_disk_space`).
- **The paid Veo call cannot work now, and it has never run against the real service.** Google shut its model, `veo-3.1-generate-preview`, down on 22 October 2026 ([Google's list](https://ai.google.dev/gemini-api/docs/deprecations)). Every test uses a fake `curl` that answers as Google's guide describes, so do not rely on the paid call or on `clipnic flow fetch` (`crates/vh-codefilm/src/flow.rs`, `crates/vh-codefilm/src/paid_jobs.rs`).
- Google deletes a finished video after two days. Clipnic says so and does not fetch it by itself (`crates/vh-codefilm/src/paid_jobs.rs::fetch_paid_video`).
- `huashu_design ref_board` goes online outside the sandbox, and so does `darwin screenshot` when you start Clipnic with `CLIPNIC_DARWIN_ALLOW_NETWORK=1` (`crates/vh-codefilm/src/huashu_design.rs`, `crates/vh-mcp/src/mcp2/tools.rs`).
- Long targets and costs are cut off on the card in the History section of Final check (`crates/vh-app/src/views/approvals_scorecard.rs::render_gates_inspector_panel`).
- The stated cost is text for you to read. Nothing compares it with what Google charges (`crates/vh-ledger/src/lib.rs::check_card_text`).
- A run-code approval covers a folder by name, not the files in it. Code changed after the click still runs, in the sandbox (`crates/vh-mcp/src/mcp2/tools.rs::require_run_code_approval`).
- Downloads, imported clips, caption burns and crew sound files may contain damaged packets, because ordinary files do (`crates/vh-media/src/lib.rs::verify_outside_media`).
- Damage that FFmpeg decodes without reporting an error passes the check: any altered sound in a WAV, and small damage in other formats, most often in WebM overlays (`crates/vh-media/src/lib.rs::verify_full_decode`).
- Pexels downloads follow HTTPS redirects without checking the new host (`crates/vh-media/src/pexels.rs`).
- The app is tested on Linux. Sandboxed renders are refused elsewhere (`crates/vh-codefilm/src/sandbox.rs::unsupported_host_refuses_untrusted_render_before_backend_discovery`).
