"""Fill missing CLI inputs from the command's own argument definitions."""
import argparse
import shlex
import sys


def interactive(words):
    # Everything after -- belongs to a forwarded command or a native node.
    return sys.stdin.isatty() and not {"--json", "--yes", "-y", "--help", "-h"}.intersection(words)


def prompt(label, convert):
    while True:
        print(f"{label}: ", end="", file=sys.stderr, flush=True)
        raw = sys.stdin.readline()
        if not raw:
            raise KeyboardInterrupt
        try:
            value = raw.strip()
            if not value:
                raise ValueError("enter a value")
            return convert(value)
        except (ValueError, argparse.ArgumentTypeError) as error:
            print(f"  {error}", file=sys.stderr)


def argument_name(action):
    return action.option_strings[0] if action.option_strings else (
        action.metavar if isinstance(action.metavar, str) else action.dest.replace("_", " "))


def ask_argument(action, nargs):
    label = argument_name(action)
    if action.help not in (None, argparse.SUPPRESS):
        print(f"  {action.help}", file=sys.stderr)
    if action.choices is not None:
        label += " (" + ", ".join(map(str, action.choices)) + ")"
    if nargs == 0:
        return [label] if prompt(label + " (yes or no)", yes_or_no) else []
    many = nargs in ("+", "*") or isinstance(nargs, int) and nargs > 1

    def validate(raw):
        values = shlex.split(raw) if many else [raw]
        if not values or (isinstance(nargs, int) and len(values) != nargs):
            raise ValueError(f"enter {nargs if isinstance(nargs, int) else 'one or more'} value(s)")
        for value in values:
            try:
                parsed = action.type(value) if action.type else value
            except (TypeError, ValueError, argparse.ArgumentTypeError) as error:
                raise ValueError(str(error) or f"invalid value {value!r}") from error
            if action.choices is not None and parsed not in action.choices:
                raise ValueError("choose " + ", ".join(map(str, action.choices)))
        return values

    values = prompt(label, validate)
    if action.option_strings:
        # Binding each one-value flag avoids interpreting a value as another flag.
        if len(values) == 1:
            return [action.option_strings[0] + "=" + values[0]]
        return [action.option_strings[0], *values]
    return values


def yes_or_no(raw):
    if raw.lower() in ("y", "yes", "n", "no"):
        return raw.lower() in ("y", "yes")
    raise ValueError("enter yes or no")


def approve(title, rows):
    print(title, file=sys.stderr)
    for label, value in rows:
        if value is not None:
            print(f"  {label:<16}{value}", file=sys.stderr)
    print("Continue? [y/N] ", end="", flush=True, file=sys.stderr)
    return sys.stdin.readline().strip().lower() in ("y", "yes")


def collect_arguments(parser, words, extra_required=None, before_inputs=None):
    """Use a permissive inspection pass to find the selected leaf and supplied values.

    Only terminal invocations take this path. The real parser still processes
    the resulting argv with its original requirements and flags.
    """
    words = list(words)
    if not interactive(words):
        return words
    extra_required = extra_required or (lambda path, args: ())
    parsers, changed, groups, seen = {}, {}, {}, set()

    def inspect(current, path):
        parsers[path] = current
        current._defaults["_guide_path"] = path
        original = current._get_values

        def record(action, values):
            if values or action.nargs == 0:
                seen.add(action)
            return original(action, values)

        current._get_values = record
        for group in current._mutually_exclusive_groups:
            groups[group] = group.required
            group.required = False
        for action in current._actions:
            if isinstance(action, argparse._SubParsersAction):
                for name, child in action.choices.items():
                    if child not in parsers.values():
                        inspect(child, (*path, name))
                continue
            if action in changed:
                continue
            changed[action] = (action.required, action.nargs)
            action.required = False
            if not action.option_strings and action.nargs in (None, "+"):
                action.nargs = "?" if action.nargs is None else "*"

    try:
        inspect(parser, ())
        partial, unknown = parser.parse_known_args(words)
    finally:
        for current in parsers.values():
            del current._get_values
            current._defaults.pop("_guide_path", None)
        for group, required in groups.items():
            group.required = required
        for action, (required, nargs) in changed.items():
            action.required, action.nargs = required, nargs

    if unknown:
        return words
    if before_inputs:
        before_inputs(partial)
    current = parsers[partial._guide_path]
    required = set(extra_required(partial._guide_path, partial))
    choices = {action: group for group in current._mutually_exclusive_groups if group.required
               for action in group._group_actions}
    positionals, flags = [], []
    for action in current._actions:
        if action not in changed or action in seen or action.nargs == argparse.REMAINDER:
            continue
        group = choices.get(action)
        if group:
            alternatives = group._group_actions
            if any(item in seen for item in alternatives):
                continue
            names = [argument_name(item) for item in alternatives]

            def select(raw):
                if raw in names:
                    return alternatives[names.index(raw)]
                if raw.isdecimal() and 1 <= int(raw) <= len(names):
                    return alternatives[int(raw) - 1]
                raise ValueError("enter a listed name or number")

            action = prompt("Choose " + " or ".join(f"{i}. {name}" for i, name in enumerate(names, 1)), select)
            seen.add(action)
        elif not (action.dest in required or action.required and
                  (action.option_strings or action.nargs not in ("?", "*"))):
            continue
        target = flags if action.option_strings else positionals
        target.extend(ask_argument(action, changed[action][1]))
    before, separator, after = words, [], []
    if "--" in words:
        split = words.index("--")
        before, separator, after = words[:split], ["--"], words[split + 1:]
    return [*before, *positionals, *flags, *separator, *after]
