// The file organization request. Its destination says which fields go
// together, which the server's struct does not, so it stays written by hand.
// The other catalog types are generated; see `src/generated/api/catalog.ts`.

export type OrganizationOperation =
  | { kind: 'merge_targets'; source_target_id: number; destination_target_id: number }
  | {
      kind: 'move_images';
      image_ids: number[];
      destination:
        | { target_id: number }
        | { project_id: number; new_target_name: string }
        | { new_project_name: string; new_target_name: string };
    }
  | {
      kind: 'move_target';
      target_id: number;
      destination: { project_id: number } | { new_project_name: string };
    };
