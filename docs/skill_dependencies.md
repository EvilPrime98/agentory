# Skill dependencies

Show when a skill needs another skill that Claude cannot use in the current project, without going outside the SKILL.md standards. Claude Code documents no way for one skill to declare or check another, so Agentory reads an optional declaration of its own and the mentions already in each skill's text, and offers a fix on the affected row. Not implemented yet.

## Decisions

- **Standards:** nothing may break Claude Code's standards.
- **Detection:** declared requirements plus mentions inferred from the body. Existing skills are covered today, and authors can be exact.
- **Declaration:** an optional entry under the `metadata` frontmatter field, `agentory-requires`, holding one space-separated string. `metadata` is a standard field, and the prefix avoids clashing with another tool's key.

  ```yaml
  ---
  name: grill-me-into-docs
  description: ...
  metadata:
    agentory-requires: "grilling grill-to-docs"
  ---
  ```

- **Mentions:** a known skill name written as a reference in the body: in backticks, in quotes or as `/name`.
- **Known names:** only project, global and inherited skill folders. No repo cache, marketplace or network.
- **Checked skills:** every turned-on skill, whether project, global or inherited.
- **Severity:** a missing declared requirement is a warning. A missing mention is a neutral "also mentions" note, because some mentions are only examples.
- **Surface:** on the affected skill's row, so it is visible without running anything. See the first open question about which tab.
- **Fix:** a button on the row turns the needed skill on, or installs it. The user decides each time.
- **No blocking:** turning off or uninstalling a needed skill goes ahead, and the dependent's row then warns.
- **Availability:** a needed skill is available if any copy with that name is on for the project.
- **Declared and not found:** the row offers to install it from the configured repos. If no repo has it, the usual install error shows. Repo installs have no review step; only marketplace installs and "Update to latest" do.
- **Name handling:** a skill's mention of its own name is ignored, a name both declared and mentioned shows only as declared, and names with a plugin prefix (`plugin:skill`) are skipped.

## Findings from the code

- `parse_skill` (`src/backend/spm/store.rs`) reads `name`, `description`, `argument-hint` and the body. It does not read `metadata`, and its field lookup matches only top-level keys.
- A skill answers to its folder name and its frontmatter `name` (`skill_names`, same file).
- `list_skills`, `list_globals` and `list_inherited` (same file) already list the local skills. `read_snapshot` (`src/backend/spm/mod.rs`) gathers project, global and inherited skills for the page.
- In `src/ui/pages/skills.rs`, `installed_tab` lists only project skills (on disk or declared in `spm.json`). Global and inherited skills are on the Sources tab (`sources_tab`, `inherited_group`).
- The global group is shown only when isolation is off and the selected project is not the global one (`show_globals`).
- Global and inherited rows have an on/off checkbox. Project rows have none.
- The inherited checkbox is locked while inheritance is stopped, or when a global skill has the same name.
- `set_skill_enabled` (`src/backend/spm/mod.rs`) re-runs `sync_inherited` while inheritance is stopped, which turns an inherited skill back off unless a project or global skill has its name.
- Overrides are keyed by name (`adr/0023-skill-overrides-are-keyed-by-name.md`).
- The Agent Skills specification defines `metadata` as a map from string keys to string values and has no field for skill dependencies. Claude Code's skills page says it does not act on `metadata`; that page was truncated when read.
- Of the specification's and Claude Code's fields, a new top-level key such as `requires` would be in neither. Claude Code ignores unknown keys, but claude.ai uploads reject them.
- Skills in `~/.claude/skills` refer to each other only in prose, for example `com-factory` naming `less-is-more` in backticks.

New UI strings go in both `assets/locales/en.json` and `assets/locales/es.json`.

## Edge cases

- A skill's text names another only as an example (`skill-modernize` names `grill-me`): it shows as a neutral note.
- A mention of a skill that is in no local folder is not detected. In practice, mentions flag only skills that exist locally and are turned off.
- A declared requirement that is a built-in Claude Code skill would wrongly show as not found.
- A needed skill that is on but has `disable-model-invocation` is not flagged, although another skill cannot call it.

## Out of scope

- Entries in the doctor report.
- Installing requirements automatically along with a skill.
- A requirements field in the New skill tab.
- Checking `disable-model-invocation`.
- Plugin `dependencies` in `plugin.json`.
- A confirmation before turning off or uninstalling a needed skill.

## Open questions

- Where the warnings for global and inherited skills go. The session chose "Installed tab rows" for all three groups, but only project skills are on the Installed tab; the other two groups are on the Sources tab.
- What the turn-on button does for a global skill while isolation is on. The global group is hidden then, and applying isolation again would turn the skill back off.
- What the turn-on button does for an inherited skill while inheritance is stopped, since the override is put back at once.
