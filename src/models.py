from __future__ import annotations

import json
from dataclasses import dataclass, field
from pathlib import Path


@dataclass(frozen=True)
class Subsystem:
    name: str
    path: str
    file_count: int
    notes: str


@dataclass(frozen=True)
class PortingModule:
    name: str
    responsibility: str
    source_hint: str
    status: str = 'planned'


@dataclass(frozen=True)
class PermissionDenial:
    tool_name: str
    reason: str
    status: str = 'blocked'


@dataclass(frozen=True)
class UsageSummary:
    input_tokens: int = 0
    output_tokens: int = 0

    def add_turn(self, prompt: str, output: str) -> 'UsageSummary':
        return UsageSummary(
            input_tokens=self.input_tokens + len(prompt.split()),
            output_tokens=self.output_tokens + len(output.split()),
        )


@dataclass
class PortingBacklog:
    title: str
    modules: list[PortingModule] = field(default_factory=list)

    def summary_lines(self) -> list[str]:
        return [
            f'- {module.name} [{module.status}] — {module.responsibility} (from {module.source_hint})'
            for module in self.modules
        ]


def load_mirrored_snapshot(path: Path) -> tuple[PortingModule, ...]:
    return tuple(
        PortingModule(
            name=entry['name'],
            responsibility=entry['responsibility'],
            source_hint=entry['source_hint'],
            status='mirrored',
        )
        for entry in json.loads(path.read_text())
    )


def find_mirrored_module(
    modules: tuple[PortingModule, ...],
    name: str,
    aliases: dict[str, str] | None = None,
    strip: bool = False,
) -> PortingModule | None:
    normalized = name.strip().lower() if strip else name.lower()
    needle = aliases.get(normalized, normalized) if aliases else normalized
    return next((module for module in modules if module.name.lower() == needle), None)


def filter_mirrored_modules(
    modules: tuple[PortingModule, ...],
    query: str,
    limit: int = 20,
    strip: bool = False,
    sort_by_relevance: bool = False,
) -> list[PortingModule]:
    needle = query.strip().lower() if strip else query.lower()
    matches = [m for m in modules if needle in m.name.lower() or needle in m.source_hint.lower()]
    if sort_by_relevance:
        matches.sort(key=lambda m: (m.name.lower() != needle, not m.name.lower().startswith(needle), needle not in m.name.lower()))
    return matches[:limit]


def render_mirrored_index(
    label: str,
    all_modules: tuple[PortingModule, ...],
    selected: list[PortingModule],
    query: str | None = None,
) -> str:
    lines = [f'{label}: {len(all_modules)}', '']
    if query:
        lines.extend((f'Filtered by: {query}', ''))
    lines.extend(f'- {module.name} — {module.source_hint}' for module in selected)
    return '\n'.join(lines)
