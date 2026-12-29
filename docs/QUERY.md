# Find light frames with a query

Open a project or target in the image grid. Choose the filters you normally
use, then choose **View → Advanced query**. **Scope** shows the expression
for those filters. Click **Close query editor** to hide the editor and keep
the query applied. You can reopen it in **Sequence** from the same menu.
In a mosaic sequence, click **Advanced query** beside the mosaic name.

## Compare frames with similar exposures

For example, to find unusually soft red frames, select the red filter and
choose **View → Advanced query**.

1. Check **Scope**. If your filter is called R, the expression includes
   `filter in ('R')`. To compare only five-minute exposures, add
   `and exptime == 300`.
2. In **Match**, enter `hfr > median(hfr) + 2 * mad(hfr)`. This finds
   frames whose half-flux radius exceeds the median by more than two
   median absolute deviations.
3. Click **Apply query**. Check the match count and inspect the frames in
   the grid or **Sequence**. The URL keeps your selection when you reload
   the view or share the link.

Editing **Scope** replaces the filters it describes. Editing only **Match**
keeps the ordinary filters active. You can change the filter from R to G
to repeat the comparison with a new median. Click **Reset query** to clear
both expressions and the filters. Your current project and target stay selected.

Statistics in **Match** use every frame in **Scope**, even when results
span several pages. If you put both conditions in **Match**, the median
includes the other filters too. Sequence scores still use the original
comparison groups. Hiding a frame cannot change another frame's score.

## Choose fields

Start typing a field name in **Scope** or **Match**. Click a suggestion
or use the arrow keys and press Enter. Press Escape to dismiss suggestions.
Use **Insert field** to browse all fields and their units.

If no frames appear, open **View**. A warning icon beside **Advanced query**
indicates a query error. Open the editor, correct the underlined text and
click **Apply query** again.

| Find | Expression |
|---|---|
| Accepted hydrogen-alpha lights | `accepted and filter in ('Ha', 'H-alpha')` |
| Pending frames of the Iris Nebula | `pending and includes(target, '7023')` |
| Exposures from one observing night | `night == '2024-01-15'` |
| Frames captured during a UTC hour | `date == '2024-01-16T03'` |
| Frames with fewer stars than usual | `stars < percentile(stars, 10)` |
| Frames without a measured HFR | `missing(hfr)` |
| Frames flagged for clouds or tracking errors | `likely_clouds or tracking_error` |
| Solved frames covering a point | `solved and contains(315.4, 68.16)` |
| Centers within half a degree of a point | `angsep(315.4, 68.16) < 0.5` |

Only a true result selects a frame. For example, `not (hfr > 3)` excludes
frames with no HFR measurement. Use `missing(hfr) or hfr <= 3` to include
them. Aggregates skip missing measurements. A query never starts a scan
or a plate solve.

- `hfr` and `stars` read stored image metadata. `scan_hfr` and `scan_stars`
  use quality scans. Use `analyzed` to check for star or spatial measurements.
  [Quality screening](SCREENING.md) explains what the flags mean.
- `date` uses UTC. A day, hour or minute includes that entire period.
  `night` uses the view's observing-night setting. A frame taken after
  midnight can belong to the previous evening.
- Give right ascension and declination in degrees. `angsep` uses the
  solved center when available and falls back to recorded coordinates.
  `contains` also needs the frame's size, orientation and parity.
  Use `solved` to require a current pixel solution.
- Camera, site and pointing fields depend on the metadata in the catalog.
  Older imports may lack these details. PSF Guard does not reopen the source
  files to fill in missing fields.

## Expression reference

| Operation | Syntax |
|---|---|
| Compare | `==`, `!=`, `<`, `<=`, `>`, `>=`, `between 60 and 300` (inclusive), `in ('R', 'G')` |
| Combine | `and`, `or`, `not`, parentheses |
| Match text | `includes(target, 'iris')`, `filename like 'iris%.fits'`. In a pattern, `%` matches any number of characters and `_` matches one. Text comparisons ignore case. Double a quote inside a string, as in `'Barnard''s Loop'`. |
| Check evidence | `present(hfr)`, `missing(hfr)`, `has('likely_clouds')` |
| Calculate | `+`, `-`, `*`, `/`, `%`, `^`, `abs`, `sqrt`, `log` (natural), `log10` |
| Summarize the selection | `count`, `sum`, `min`, `max`, `mean`, `median`, `std`, `mad`, `madstd` (1.4826 times MAD), `percentile(field, 0–100)` |

## Query a catalog from the command line

Pass a database file or a registered catalog ID. Use a single filter and
exposure duration in the scope when comparing star counts.

```sh
psf-guard query db.sqlite 'stars < median(stars)' \
  --scope "filter == 'R' and exptime == 300" --sort stars --format csv

psf-guard query db.sqlite 'accepted and solved' --paths
```

The command opens the database read-only. Choose `table` (the default),
`json` or `csv` with `--format`. Use `--paths` to print only recorded paths,
one per line. Use `--registry` for a nondefault registry. If the command
cannot locate the catalog's cached measurements, pass `--catalog-cache`
with the path to that catalog's cache folder, including the database ID.
Use the server for calibration findings and flat group selections.

## Query the server

Use `GET /api/db/{id}/query/fields` to list names, aliases, units, types
and sources. Send a URL-encoded expression as `where` to
`GET /api/db/{id}/images` or send JSON to `POST /api/db/{id}/images/query`.

```json
{
  "scope": "filter == 'R' and exptime == 300",
  "where": "stars < median(stars)",
  "sort": "stars,-date",
  "limit": 50,
  "offset": 0
}
```

Omit `project_id` and `target_id` to search the whole catalog. Project,
target, `status` and `filter_name` restrict the input before `scope`.
Set `fields` to a comma-separated list such as `id,filter,hfr,quality` to
return just those query values. Missing measurements appear as `null` and
`date` uses Unix seconds. Omit `fields` for complete image records.
Prefix a sort field with `-` for descending order. Missing values sort
last and the image ID breaks ties. The server applies paging after sorting.
For all matching IDs without paging, post the same selection to
`/api/db/{id}/images/query/ids`.

An invalid expression returns HTTP 400. The error includes
`code: invalid_expression`, the input name, a message and a character
position starting at 1. [MCP clients](MCP.md) can use `query_fields` and
`list_images` with the same expressions.
