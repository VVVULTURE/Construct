# Contributing

Thanks for your interest. Construct is young, so small, well-tested changes are the most useful.

## Ground rules

* **Tests with every geometry change.** Prefer an analytic answer: a volume, length or angle you
  can compute by hand. "It looks right" is not a test.
* **Statuses stay honest.** If you implement or extend a feature, update FEATURE_STATUS.md, using
  only the fixed status list at its top. Mark a feature "Tested" only when an automated test
  exercises it.
* **No kernel types above `construct-geom`.** New kernel capabilities go into the
  `KernelSession` trait first, then the backend.
* **Every document change goes through `Command`.** That keeps undo, scripting and files working.
* **Never execute file contents.** Importers parse data with size limits. Don't add formats that
  embed scripts unless the script parts are ignored.
* **Never overwrite user files silently.** Save stays atomic and keeps `.bak`. New writers follow
  the same pattern.
* **Document dependencies.** A new dependency needs a licence compatible with GPL-3.0-or-later.
  Proprietary or closed-source dependencies are not accepted.

## Workflow

```sh
cargo clippy --workspace --all-targets
cargo test --workspace
```

Do not run `cargo fmt`: this code is not formatted with rustfmt, and running it buries the change
in tens of thousands of lines. Match the code around yours.

The workspace builds without warnings; keep it that way.

## Persistent naming changes

Changing how faces or edges are named breaks stored references in existing documents.
Any such change needs:

* a format-version bump and a migration in `Document::from_json`;
* a test that loads a document saved before the change.

## Licence

By contributing you agree that your contribution is licensed under GPL-3.0-or-later.
