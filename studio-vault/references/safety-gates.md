# Safety Gates (2026-12-14)

1. Strict credential hygiene: no credentials, API keys, tokens, or secrets in vault notes, prompts, transcripts, or render sandboxes.
2. Default read-only inspection on `.raw/`, `wiki/`, and external references; mutate project files only inside the active workspace after explicit user direction.
3. CaMeL static pre-scan (`vh-codefilm::scan_untrusted_source_tree`) on all fetched `21st.dev` and generated `fframes` code before bundling or execution.
4. Single-use `vh-ledger` approvals with an explicit rollback plan before spend, cloud upload, publish, external transmission, or destructive delete.
5. Remotion company-licence disclosure (`https://www.remotion.dev/license`) prior to commercial team renders.
6. NVIDIA Maxine NIMs run strictly one at a time and stop immediately after.
