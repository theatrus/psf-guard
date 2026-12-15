/** The number a collaboration's members call a panel by. The coordinator
 *  sends each panel's index counted from zero, and its own programs show
 *  panels counted from one, so index 2 is panel 3. Targets are named the
 *  same way: `M31 Panel 3`. */
export const collaborationPanelNumber = (index: number): number => index + 1;
