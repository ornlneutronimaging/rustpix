# rustpix HDF5 / NeXus Schema (scipp-compatible)

This document defines the on-disk HDF5 layout for rustpix event data and
histograms. The goal is **scipp compatibility** via **NeXus**, using
**NXevent_data** for events and **NXdata** for histograms, while keeping the
layout simple and stable for large files. SNS/ISIS event files commonly use
NXevent_data, and Mantid expects NXevent_data groups when loading event data.

This is a **format contract** for issues #47 and #48.

## Goals

- Bounded-memory processing for large TPX3 datasets.
- scipp-compatible layout via NeXus (NXevent_data + NXdata).
- Clear units and metadata to support TOF <-> eV conversion.
- Optional fields (tot, chip_id, cluster_id) are truly optional.

## File-level conventions

- Root group has attribute: `rustpix_format_version = "0.1"`.
- All groups use `NX_class` attributes where applicable.
- Units are stored as dataset attributes: `units = "ns"`, `"pixel"`, `"deg"`, etc.
- Endianness is native (HDF5 handles portability).
- If a dataset is optional and not present, readers must return `None`.
- Versioning policy: `rustpix_format_version` follows semantic versioning. Major
  changes may be breaking, minor versions are additive. NeXus base classes carry
  their own versions and should be validated by readers.

## Top-level structure

```
/
  rustpix_format_version = "0.1"
  entry/                     (NXentry)
    hits/                    (NXevent_data) [optional]
    neutrons/                (NXevent_data) [optional]
    histogram/               (NXdata)       [optional]
    pixel_masks/             (NXdata)       [optional]
    metadata/                (group)        [optional]
```

## Event data (hits / neutrons) — NXevent_data

Event groups follow the NeXus **NXevent_data** base class, which is used by
SNS/ISIS event files and expected by Mantid.

Group attributes:

- `NX_class = "NXevent_data"`

### Required datasets (ns units)

| Name               | Type | Shape | Units | Notes |
|--------------------|------|-------|-------|-------|
| `event_id`         | i32  | (N)   | id    | detector element id (see mapping below) |
| `event_time_offset`| u64  | (N)   | ns    | time-of-flight relative to pulse start |

### Pulse indexing (required for pulsed sources)

| Name             | Type | Shape | Units | Notes |
|------------------|------|-------|-------|-------|
| `event_time_zero`| u64  | (J)   | ns    | Start time of each pulse. The CLI writes it relative to each input's first written pulse, each later input continuing one tick after the previous input's last pulse. Python `process_tpx3_neutrons` writes the detector's TDC time; with `time_ordered=False`, and from `cluster_hits`, all events are written as one pulse at 0. |
| `event_index`    | i32  | (J)   | id    | index into event arrays for each pulse |

These fields are part of the NXevent_data definition and are standard for pulsed
sources.

### Optional datasets

| Name                  | Type | Shape | Units | Notes |
|-----------------------|------|-------|-------|-------|
| `time_over_threshold` | u64  | (N)   | ns    | time-over-threshold in nanoseconds |
| `chip_id`             | u8   | (N)   | id    | chip identifier |
| `cluster_id`          | i32  | (N)   | id    | cluster assignment |
| `n_hits`              | u16  | (N)   | count | hits per neutron (neutrons only) |
| `x`                   | u16 (hits), f64 (neutrons) | (N) | pixel | global pixel X (auxiliary) |
| `y`                   | u16 (hits), f64 (neutrons) | (N) | pixel | global pixel Y (auxiliary) |

Cluster assignment convention:

- `cluster_id >= 0` : valid cluster index
- `cluster_id = -1` : unclustered / noise

### event_id mapping

For imaging data, `event_id` SHOULD be present for NeXus compatibility. The
mapping from `event_id` to pixel coordinates should be documented. Recommended
simple mapping:

```
event_id = y * x_size + x
```

with group attributes `x_size` and `y_size`. The auxiliary `x` and `y` datasets
may also be provided for direct access and visualization.

For `neutrons`, `x` and `y` are `f64` centroids in super-resolution units, and
the group attribute `super_resolution_factor` (f64) gives the scale. The
`event_id` uses the pixel `round(x / super_resolution_factor)` (likewise for
`y`). Writers reject events outside `x_size` x `y_size`.

A pulse in which no event survives is not listed in `event_time_zero` /
`event_index`, so the pulse count is that of pulses with events.

### Pixel masks (optional)

`entry/pixel_masks` (`NX_class = "NXdata"`) holds `dead` and `hot` masks of
shape (`y_size`, `x_size`), with attributes `x_size`, `y_size`, `hot_sigma`,
`hot_threshold`, `mean` and `std_dev` describing how they were computed.

### Conversion metadata (attributes)

Used for optional TOF -> eV conversion and for schema self-description:

- `flight_path_m` (f64) - effective flight path length
- `tof_offset_ns` (f64) - instrument TOF window shift
- `energy_axis_kind` (string) - typically `"tof"`

If `flight_path_m` or `tof_offset_ns` is missing, readers must not attempt energy
conversion.

**Canonical location:** store these attributes at `/entry` and optionally
duplicate them on `hits`, `neutrons`, and `histogram`. If both entry-level and
group-level values are present, the group-level values take precedence; readers
may warn on mismatches.

## Histogram / hyperspectra — NXdata

Histogram data is stored in a single `NXdata` group named `histogram`.

Group attributes:

- `NX_class = "NXdata"`
- `signal = "counts"`
- `axes = ["rot_angle", "y", "x", "time_of_flight"]`
- `<axis>_indices` attributes must be present with integer indices
  (`rot_angle_indices=0`, `y_indices=1`, `x_indices=2`,
   `time_of_flight_indices=3`, etc.)

NeXus specifies that `AXISNAME_indices` attributes are integer arrays (scalar
integers are valid for 1-D axes) and that axis lengths must match the data
dimensions (or be length+1 for histogram edges).

### Required datasets

| Name             | Type | Shape        | Units | Notes |
|------------------|------|--------------|-------|-------|
| `counts`         | u64  | (R, Y, X, E) | count | histogram counts |
| `rot_angle`      | f64  | (R)          | deg   | rotation angle |
| `y`              | f64  | (Y)          | pixel | Y axis (centers or edges) |
| `x`              | f64  | (X)          | pixel | X axis (centers or edges) |
| `time_of_flight` | f64  | (E)          | ns    | TOF axis (centers or edges) |

Axis representation:

- **Centers**: axis length = N, `axis_mode = "centers"`
- **Edges**: axis length = N+1, `axis_mode = "edges"`

Writers must set `axis_mode` for each axis dataset to disambiguate centers vs
edges. The axes attribute defines the mapping, so consumers should not assume
a particular axis order beyond `axes`/`_indices`.

### Optional derived energy axis

If **both** `flight_path_m` and `tof_offset_ns` are provided, store a derived
energy axis:

| Name        | Type | Shape | Units | Notes |
|-------------|------|-------|-------|-------|
| `energy_eV` | f64  | (E)   | eV    | energy axis derived from TOF |

If either metadata field is missing, `energy_eV` must be absent.

Relationship between TOF and energy:

Mantid defines energy conversion from TOF using the non-relativistic relation
`E = (m_n / 2) * (L / t)^2`, where `t` is the time-of-flight and `L` is
source-to-detector flight path.

For rustpix, use:

```
TOF_seconds = (event_time_offset_ns + tof_offset_ns) * 1e-9
```

and apply the standard relation above. `energy_eV` is derived data; readers may
use it directly but should treat it as consistent with `time_of_flight` and the
conversion metadata.

## Metadata group (optional)

`/entry/metadata` may contain JSON or structured datasets for:

- detector config (chip transforms, pixel size, etc.)
- clustering config
- extraction config
- processing provenance (git sha, rustpix version)
- instrument context (facility/instrument name, run id)

Preferred JSON storage: a UTF-8 string dataset named `metadata_json`. If structured
datasets are used instead, they must be additive and documented.

## Round-trip expectations

- **Events:** read/write preserves all datasets and units. Optional datasets
  must round-trip if present and return `None` if absent.
- **Histograms:** read/write preserves counts and axes. `energy_eV` must
  round-trip when present and be omitted otherwise.
- **Units:** units attributes must be preserved.

## ORNL SNS/HFIR NXsnsevent Schema

rustpix also supports export in the ORNL SNS/HFIR `NXsnsevent` schema used by
instruments like VENUS (BL10). This is a separate export mode available in both
the GUI (as "HDF5 (SNS NXsnsevent)") and the CLI (via `.nxs.h5` file extension).

The SNS schema differs from the generic rustpix NeXus schema in several key ways:

### File structure

```
/
  entry/                           (NXentry, definition="NXsnsevent")
    run_number                     (string)
    experiment_identifier          (string, e.g. "IPTS-XXXXX")
    start_time                     (string, ISO 8601)
    end_time                       (string, ISO 8601)
    duration                       (f64, seconds)
    proton_charge                  (f64, picoCoulombs; 0 if not given)
    title                          (string, optional)
    total_counts                   (u64)
    total_pulses                   (u64)
    bank{N}_events/                (NXevent_data)
      event_id                     (u32, N)
      event_time_offset            (f32, N) [units="microsecond"]
      event_time_zero              (f64, P) [units="second"]
      event_index                  (u64, P)
      total_counts                 (u64, shape (1,))
    instrument/                    (NXinstrument)
      name                         (string, e.g. "VENUS")
      beamline                     (string, e.g. "BL10")
      bank{N}/                     hard link to /entry/bank{N}_events
      instrument_xml/              (NXnote, optional)
        data                       (string, IDF XML)
        type                       "text/xml"
    DASlogs/                       (NXcollection)
      {pv_name}/                   (NXlog)
        time                       (f64[], seconds from start)
        value                      (f64[])
    sample/                        (NXsample)
      name                         (string)
```

### Key differences from generic schema

| Aspect | Generic rustpix | SNS NXsnsevent |
|--------|----------------|----------------|
| Pixel ID | `i32`, `y * x_size + x` | `u32`, `bank_offset + row * width + col` |
| TOF | `u64` nanoseconds | `f32` microseconds |
| Pulse time | `u64` nanoseconds | `f64` seconds (from run start) |
| Event index | `i32` | `u64` |
| Groups | `/entry/hits/`, `/entry/neutrons/` | `/entry/bank{N}_events/` |
| Instrument | none | hard-linked detector banks |
| Run metadata | optional JSON | required NXsnsevent fields |

### Pixel ID mapping (VENUS example)

For VENUS bank100 (512x512 TPX3 detector):

```
event_id = bank_offset + row * width + col
         = 1,000,000 + row * 512 + col

Range: 1,000,000 to 1,262,143
```

Note: rustpix internally uses 514x514 coordinates (with 2-pixel chip gaps).
The SNS schema uses a 512x512 pixel grid. The SNS writer handles the
514x514→512x512 gap-pixel remapping automatically via `SnsBankConfig.gap_columns`
and `SnsBankConfig.gap_rows` (e.g., `SnsWriteOptions::venus_defaults()` sets
these for VENUS). Callers should provide raw 514x514 TPX3 coordinates and must
not pre-remap them.

### Time conversions

```
TOF (microseconds) = tof_25ns_ticks * 25 / 1000
Pulse time (seconds) = (pulse_ns - run_start_ns) / 1e9
```

### VENUS defaults

The `SnsWriteOptions::venus_defaults()` constructor creates standard settings:

- Bank: `bank100`, pixel ID offset 1,000,000, 512x512
- Instrument: `VENUS`, beamline `BL10`

## Notes for implementers

- For large datasets, use chunked writes and avoid full in-memory copies.
- Recommended starting point for events: chunk along the `event` dimension with
  50k–200k events per chunk (target ~1–8 MiB per chunk depending on columns).
- For histograms, chunk along slowest-changing dimensions (e.g., `rot_angle`) and
  keep `x`, `y`, and `time_of_flight` contiguous for fast slicing.
- Compression: start with gzip/deflate level 1–4 for balanced I/O; adjust based
  on benchmarks. Consider shuffle + compression for integer datasets.
- Use `u64` for `event_time_offset` and `event_time_zero` in ns to prevent
  overflow when converting from 25 ns ticks.
