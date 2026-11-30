import type { StudioEditCommand } from '../../api/types';

/**
 * What a command sets, when a later command of the same kind for the same
 * thing replaces it: a slider that moves sends many, and only its last
 * value matters. Null for a command that is never replaced.
 */
export function replacedBy(command: StudioEditCommand): string | null {
  switch (command.command) {
    case 'set_step_setting':
      return `${command.command}|${command.step}|${command.path}`;
    case 'set_step_enabled':
    case 'set_step_opacity':
      return `${command.command}|${command.step}`;
    case 'set_layer_enabled':
    case 'set_layer_opacity':
    case 'set_layer_blend':
      return `${command.command}|${command.layer}`;
    case 'set_hdr':
    case 'set_headroom':
    case 'set_knee':
      return command.command;
    case 'set_range_mask':
      return `${command.command}|${command.of}|${Object.keys(command).filter((key) => key !== 'command' && key !== 'of').sort().join(',')}`;
    default:
      return null;
  }
}

/**
 * `commands` with `next` at its end. When the last command sets the same
 * thing, `next` takes its place, so a slider that was moved is one command.
 * Only the last is replaced: an earlier one may have a command after it
 * that depends on it, such as a stretch's kind before one of its settings.
 */
export function withCommand(commands: StudioEditCommand[], next: StudioEditCommand): StudioEditCommand[] {
  const last = commands[commands.length - 1];
  const key = replacedBy(next);
  if (last && key !== null && replacedBy(last) === key) {
    return [...commands.slice(0, -1), next];
  }
  return [...commands, next];
}

/** `commands` followed by `more`, replaced as [`withCommand`] replaces. */
export function withCommands(commands: StudioEditCommand[], more: StudioEditCommand[]): StudioEditCommand[] {
  return more.reduce(withCommand, commands);
}
