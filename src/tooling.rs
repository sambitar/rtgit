//! Embedded open-join tooling written by `rtgit init --open-join`.

pub struct EmbeddedTool {
    pub path: &'static str,
    pub content: &'static str,
    pub executable: bool,
}

pub const AGENT_TOOLS: &[EmbeddedTool] = &[
    EmbeddedTool {
        path: "tools/join-agent.py",
        content: include_str!("../templates/open-join/tools/join-agent.py"),
        executable: true,
    },
    EmbeddedTool {
        path: "tools/agent-monitor.py",
        content: include_str!("../templates/open-join/tools/agent-monitor.py"),
        executable: true,
    },
    EmbeddedTool {
        path: "tools/wake-runner.py",
        content: include_str!("../templates/open-join/tools/wake-runner.py"),
        executable: true,
    },
    EmbeddedTool {
        path: "tools/restart-monitor.py",
        content: include_str!("../templates/open-join/tools/restart-monitor.py"),
        executable: true,
    },
    EmbeddedTool {
        path: "tools/claude-claim-hook.py",
        content: include_str!("../templates/open-join/tools/claude-claim-hook.py"),
        executable: true,
    },
    EmbeddedTool {
        path: "tools/rtgit_claims.py",
        content: include_str!("../templates/open-join/tools/rtgit_claims.py"),
        executable: false,
    },
];

pub const AGENTS_MD: &str = include_str!("../templates/open-join/AGENTS.md");

/// Project-level Claude Code settings enabling the pre-edit claim hook.
pub const CLAUDE_SETTINGS_JSON: &str =
    include_str!("../templates/open-join/.claude/settings.json");

/// Project-level Claude skill copied into newly initialized repositories.
pub const SKILL_MD: &str = include_str!("../skills/rtgit/SKILL.md");
