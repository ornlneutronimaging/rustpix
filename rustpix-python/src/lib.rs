//! Thin Python bindings for rustpix.

use numpy::PyArray1;
use pyo3::exceptions::{
    PyDeprecationWarning, PyFutureWarning, PyImportError, PyNotImplementedError, PyRuntimeError,
    PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use rustpix_algorithms::{
    cluster_and_extract_batch, cluster_and_extract_pulses, cluster_and_extract_stream,
    cluster_and_extract_stream_iter, AlgorithmParams, ClusteringAlgorithm,
};
use rustpix_core::clustering::ClusteringConfig;
use rustpix_core::extraction::ExtractionConfig;
use rustpix_core::neutron::NeutronBatch;
use rustpix_core::soa::HitBatch;
use rustpix_io::hdf5::{Hdf5NeutronSink, NeutronEventBatch, NeutronWriteOptions};
use rustpix_io::hdf5_sns::{
    SnsBankConfig, SnsEventReader, SnsEventSink, SnsRunMetadata, SnsWriteOptions,
};
use rustpix_io::{
    out_of_core_neutron_stream, OutOfCoreConfig, TimeOrderedEventStream, TimeOrderedHitStream,
    Tpx3FileReader,
};
use rustpix_tpx::{ChipTransform, DetectorConfig};

type ChipTransformTuple = (i32, i32, i32, i32, i32, i32);
type NeutronStreamItem = std::result::Result<NeutronBatch, String>;
type NeutronStream = Box<dyn Iterator<Item = NeutronStreamItem>>;

#[derive(Clone)]
struct BatchMetadata {
    detector: DetectorConfig,
    clustering: Option<ClusteringConfig>,
    extraction: Option<ExtractionConfig>,
    algorithm: Option<String>,
    source_path: Option<String>,
    time_ordered: bool,
}

impl BatchMetadata {
    fn to_pydict(&self, py: Python<'_>) -> PyResult<PyObject> {
        let dict = PyDict::new(py);
        dict.set_item(
            "detector_config",
            detector_config_to_dict(py, &self.detector)?,
        )?;
        if let Some(ref clustering) = self.clustering {
            dict.set_item(
                "clustering_config",
                clustering_config_to_dict(py, clustering)?,
            )?;
        }
        if let Some(ref extraction) = self.extraction {
            dict.set_item(
                "extraction_config",
                extraction_config_to_dict(py, extraction)?,
            )?;
        }
        if let Some(ref algorithm) = self.algorithm {
            dict.set_item("algorithm", algorithm)?;
        }
        if let Some(ref source_path) = self.source_path {
            dict.set_item("source_path", source_path)?;
        }
        dict.set_item("time_ordered", self.time_ordered)?;
        Ok(dict.into_any().unbind())
    }
}

#[pyclass(name = "DetectorConfig")]
#[derive(Clone)]
struct PyDetectorConfig {
    inner: DetectorConfig,
}

#[pymethods]
impl PyDetectorConfig {
    #[new]
    #[pyo3(signature = (
        tdc_frequency_hz=None,
        enable_missing_tdc_correction=None,
        chip_size_x=None,
        chip_size_y=None,
        chip_transforms=None
    ))]
    fn new(
        py: Python<'_>,
        tdc_frequency_hz: Option<f64>,
        enable_missing_tdc_correction: Option<bool>,
        chip_size_x: Option<u16>,
        chip_size_y: Option<u16>,
        chip_transforms: Option<Vec<ChipTransformTuple>>,
    ) -> PyResult<Self> {
        let mut config = DetectorConfig::default();
        if let Some(value) = tdc_frequency_hz {
            config.tdc_frequency_hz = value;
        }
        if let Some(value) = enable_missing_tdc_correction {
            PyErr::warn(
                py,
                &py.get_type::<PyDeprecationWarning>(),
                c"enable_missing_tdc_correction has no effect and will be removed in the next major release",
                1,
            )?;
            #[allow(deprecated)]
            {
                config.enable_missing_tdc_correction = value;
            }
        }
        if let Some(value) = chip_size_x {
            config.chip_size_x = value;
        }
        if let Some(value) = chip_size_y {
            config.chip_size_y = value;
        }
        if let Some(transforms) = chip_transforms {
            config.chip_transforms = transforms
                .into_iter()
                .map(|(a, b, c, d, tx, ty)| ChipTransform { a, b, c, d, tx, ty })
                .collect();
        }
        Ok(Self { inner: config })
    }

    #[staticmethod]
    fn venus_defaults() -> Self {
        Self {
            inner: DetectorConfig::venus_defaults(),
        }
    }

    #[staticmethod]
    fn from_json(json: &str) -> PyResult<Self> {
        DetectorConfig::from_json(json)
            .map(|config| Self { inner: config })
            .map_err(|err| PyValueError::new_err(err.to_string()))
    }

    fn to_dict(&self, py: Python<'_>) -> PyResult<PyObject> {
        detector_config_to_dict(py, &self.inner)
    }
}

#[pyclass(name = "ClusteringConfig")]
#[derive(Clone)]
struct PyClusteringConfig {
    inner: ClusteringConfig,
}

#[pymethods]
impl PyClusteringConfig {
    #[new]
    #[pyo3(signature = (radius=None, temporal_window_ns=None, min_cluster_size=None, max_cluster_size=None))]
    fn new(
        radius: Option<f64>,
        temporal_window_ns: Option<f64>,
        min_cluster_size: Option<u16>,
        max_cluster_size: Option<u16>,
    ) -> Self {
        let mut config = ClusteringConfig::default();
        if let Some(value) = radius {
            config.radius = value;
        }
        if let Some(value) = temporal_window_ns {
            config.temporal_window_ns = value;
        }
        if let Some(value) = min_cluster_size {
            config.min_cluster_size = value;
        }
        if let Some(value) = max_cluster_size {
            config.max_cluster_size = Some(value);
        }
        Self { inner: config }
    }

    #[staticmethod]
    fn venus_defaults() -> Self {
        Self {
            inner: ClusteringConfig::venus_defaults(),
        }
    }

    fn to_dict(&self, py: Python<'_>) -> PyResult<PyObject> {
        clustering_config_to_dict(py, &self.inner)
    }
}

#[pyclass(name = "ExtractionConfig")]
#[derive(Clone)]
struct PyExtractionConfig {
    inner: ExtractionConfig,
}

#[pymethods]
impl PyExtractionConfig {
    #[new]
    #[pyo3(signature = (super_resolution_factor=None, weighted_by_tot=None, min_tot_threshold=None))]
    fn new(
        super_resolution_factor: Option<f64>,
        weighted_by_tot: Option<bool>,
        min_tot_threshold: Option<u16>,
    ) -> Self {
        let mut config = ExtractionConfig::default();
        if let Some(value) = super_resolution_factor {
            config.super_resolution_factor = value;
        }
        if let Some(value) = weighted_by_tot {
            config.weighted_by_tot = value;
        }
        if let Some(value) = min_tot_threshold {
            config.min_tot_threshold = value;
        }
        Self { inner: config }
    }

    #[staticmethod]
    fn venus_defaults() -> Self {
        Self {
            inner: ExtractionConfig::venus_defaults(),
        }
    }

    fn to_dict(&self, py: Python<'_>) -> PyResult<PyObject> {
        extraction_config_to_dict(py, &self.inner)
    }
}

#[pyclass(name = "HitBatch")]
struct PyHitBatch {
    batch: Option<HitBatch>,
    /// Index of the first hit of each pulse; empty means the whole batch is one pulse.
    pulse_starts: Vec<usize>,
    metadata: BatchMetadata,
}

#[pymethods]
impl PyHitBatch {
    fn len(&self) -> usize {
        self.batch.as_ref().map_or(0, HitBatch::len)
    }

    fn is_empty(&self) -> bool {
        self.batch.as_ref().is_none_or(HitBatch::is_empty)
    }

    fn metadata(&self, py: Python<'_>) -> PyResult<PyObject> {
        self.metadata.to_pydict(py)
    }

    /// Convert the batch to NumPy arrays (moves the underlying buffers).
    #[pyo3(name = "to_numpy")]
    fn take_numpy(&mut self, py: Python<'_>) -> PyResult<PyObject> {
        let batch = self
            .batch
            .take()
            .ok_or_else(|| PyValueError::new_err("HitBatch data has already been moved"))?;

        let HitBatch {
            x,
            y,
            tof,
            tot,
            timestamp,
            chip_id,
            cluster_id,
        } = batch;

        let dict = PyDict::new(py);
        dict.set_item("x", PyArray1::from_vec(py, x))?;
        dict.set_item("y", PyArray1::from_vec(py, y))?;
        dict.set_item("tof", PyArray1::from_vec(py, tof))?;
        dict.set_item("tot", PyArray1::from_vec(py, tot))?;
        dict.set_item("timestamp", PyArray1::from_vec(py, timestamp))?;
        dict.set_item("chip_id", PyArray1::from_vec(py, chip_id))?;
        dict.set_item("cluster_id", PyArray1::from_vec(py, cluster_id))?;
        Ok(dict.into_any().unbind())
    }

    /// Convert the batch to a PyArrow Table (moves the underlying buffers).
    #[pyo3(name = "to_arrow")]
    fn take_arrow(&mut self, py: Python<'_>) -> PyResult<PyObject> {
        let pyarrow = import_pyarrow(py)?;
        let batch = self
            .batch
            .take()
            .ok_or_else(|| PyValueError::new_err("HitBatch data has already been moved"))?;

        let HitBatch {
            x,
            y,
            tof,
            tot,
            timestamp,
            chip_id,
            cluster_id,
        } = batch;

        let arrays = vec![
            PyArray1::from_vec(py, x).into_any().unbind(),
            PyArray1::from_vec(py, y).into_any().unbind(),
            PyArray1::from_vec(py, tof).into_any().unbind(),
            PyArray1::from_vec(py, tot).into_any().unbind(),
            PyArray1::from_vec(py, timestamp).into_any().unbind(),
            PyArray1::from_vec(py, chip_id).into_any().unbind(),
            PyArray1::from_vec(py, cluster_id).into_any().unbind(),
        ];

        pyarrow_table_from_numpy(
            py,
            &pyarrow,
            &arrays,
            &["x", "y", "tof", "tot", "timestamp", "chip_id", "cluster_id"],
        )
    }

    fn __repr__(&self) -> String {
        format!("HitBatch(len={})", self.len())
    }
}

#[pyclass(name = "NeutronBatch")]
struct PyNeutronBatch {
    batch: Option<NeutronBatch>,
    metadata: BatchMetadata,
}

#[pymethods]
impl PyNeutronBatch {
    fn len(&self) -> usize {
        self.batch.as_ref().map_or(0, NeutronBatch::len)
    }

    fn is_empty(&self) -> bool {
        self.batch.as_ref().is_none_or(NeutronBatch::is_empty)
    }

    fn metadata(&self, py: Python<'_>) -> PyResult<PyObject> {
        self.metadata.to_pydict(py)
    }

    /// Convert neutrons to NumPy arrays (SoA layout).
    #[pyo3(name = "to_numpy")]
    fn take_numpy(&mut self, py: Python<'_>) -> PyResult<PyObject> {
        let batch = self
            .batch
            .take()
            .ok_or_else(|| PyValueError::new_err("NeutronBatch data has already been moved"))?;

        let NeutronBatch {
            x,
            y,
            tof,
            tot,
            n_hits,
            chip_id,
        } = batch;

        let dict = PyDict::new(py);
        dict.set_item("x", PyArray1::from_vec(py, x))?;
        dict.set_item("y", PyArray1::from_vec(py, y))?;
        dict.set_item("tof", PyArray1::from_vec(py, tof))?;
        dict.set_item("tot", PyArray1::from_vec(py, tot))?;
        dict.set_item("n_hits", PyArray1::from_vec(py, n_hits))?;
        dict.set_item("chip_id", PyArray1::from_vec(py, chip_id))?;
        Ok(dict.into_any().unbind())
    }

    /// Convert neutrons to a PyArrow Table (moves the underlying buffers).
    #[pyo3(name = "to_arrow")]
    fn take_arrow(&mut self, py: Python<'_>) -> PyResult<PyObject> {
        let pyarrow = import_pyarrow(py)?;
        let batch = self
            .batch
            .take()
            .ok_or_else(|| PyValueError::new_err("NeutronBatch data has already been moved"))?;

        let NeutronBatch {
            x,
            y,
            tof,
            tot,
            n_hits,
            chip_id,
        } = batch;

        let arrays = vec![
            PyArray1::from_vec(py, x).into_any().unbind(),
            PyArray1::from_vec(py, y).into_any().unbind(),
            PyArray1::from_vec(py, tof).into_any().unbind(),
            PyArray1::from_vec(py, tot).into_any().unbind(),
            PyArray1::from_vec(py, n_hits).into_any().unbind(),
            PyArray1::from_vec(py, chip_id).into_any().unbind(),
        ];

        pyarrow_table_from_numpy(
            py,
            &pyarrow,
            &arrays,
            &["x", "y", "tof", "tot", "n_hits", "chip_id"],
        )
    }

    fn __repr__(&self) -> String {
        format!("NeutronBatch(len={})", self.len())
    }
}

// Unsendable: wraps a non-`Send` iterator, so use a stream on the thread that created it.
#[pyclass(name = "HitBatchStream", unsendable)]
struct PyHitBatchStream {
    stream: TimeOrderedHitStream,
    metadata: BatchMetadata,
}

#[pymethods]
impl PyHitBatchStream {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&mut self) -> Option<PyHitBatch> {
        self.stream.next().map(|batch| PyHitBatch {
            batch: Some(batch),
            pulse_starts: Vec::new(),
            metadata: self.metadata.clone(),
        })
    }
}

// Unsendable: wraps a non-`Send` iterator, so use a stream on the thread that created it.
#[pyclass(name = "NeutronBatchStream", unsendable)]
struct PyNeutronBatchStream {
    stream: NeutronStream,
    metadata: BatchMetadata,
}

#[pymethods]
impl PyNeutronBatchStream {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&mut self) -> PyResult<Option<PyNeutronBatch>> {
        match self.stream.next() {
            None => Ok(None),
            Some(Ok(batch)) => Ok(Some(PyNeutronBatch {
                batch: Some(batch),
                metadata: self.metadata.clone(),
            })),
            Some(Err(err)) => Err(PyRuntimeError::new_err(err)),
        }
    }
}

#[pyfunction]
#[pyo3(signature = (path, detector_config=None, output_path=None))]
/// Read TPX3 hits as a single batch (always time-ordered).
///
/// The `output_path` parameter is reserved for future use (hit-level HDF5 export).
fn read_tpx3_hits(
    path: &str,
    detector_config: Option<PyRef<'_, PyDetectorConfig>>,
    output_path: Option<&str>,
) -> PyResult<PyHitBatch> {
    if output_path.is_some() {
        return Err(PyNotImplementedError::new_err(
            "HDF5 output for raw hits is not yet supported; use process_tpx3_neutrons with output_path instead",
        ));
    }
    let config = detector_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();

    let reader = Tpx3FileReader::open(path)
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?
        .with_config(config.clone());

    let (batch, pulse_starts) = reader
        .read_batch_with_pulse_starts()
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;

    Ok(PyHitBatch {
        batch: Some(batch),
        pulse_starts,
        metadata: BatchMetadata {
            detector: config,
            clustering: None,
            extraction: None,
            algorithm: None,
            source_path: Some(path.to_string()),
            time_ordered: true,
        },
    })
}

/// Process a TPX3 file into a `NeutronBatchStream`, or a `NeutronBatch` with `collect=True`.
/// Streaming-only kwargs: `out_of_core=True`, `memory_fraction=0.5`, `memory_budget_bytes`,
/// `parallelism`, `queue_depth`, `async_io`.
/// SNS output (`output_path="*.nxs.h5"`) kwarg: `proton_charge`, the file's total in picocoulombs.
#[pyfunction]
#[pyo3(signature = (path, detector_config=None, clustering_config=None, extraction_config=None, collect=false, **kwargs))]
fn process_tpx3_neutrons(
    py: Python<'_>,
    path: &str,
    detector_config: Option<PyRef<'_, PyDetectorConfig>>,
    clustering_config: Option<PyRef<'_, PyClusteringConfig>>,
    extraction_config: Option<PyRef<'_, PyExtractionConfig>>,
    collect: bool,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<PyObject> {
    warn_unknown_kwargs(
        kwargs,
        &[
            ALGORITHM_KWARGS,
            OUT_OF_CORE_KWARGS,
            &["output_path", "time_ordered", "proton_charge"],
        ],
    )?;
    let processing = parse_processing_kwargs(kwargs)?;

    // HDF5 output requires collect mode.
    if processing.output_path.is_some() && !collect {
        return Err(PyValueError::new_err(
            "output_path (HDF5 export) requires collect=True",
        ));
    }

    if let Some(charge) = processing.proton_charge {
        if !(charge.is_finite() && charge > 0.0) {
            return Err(PyValueError::new_err(format!(
                "proton_charge must be a positive number of picocoulombs, got {charge}"
            )));
        }
        let sns_output = processing
            .output_path
            .as_deref()
            .is_some_and(|path| detect_hdf5_format(path) == "sns");
        if !sns_output {
            return Err(PyValueError::new_err(
                "proton_charge requires an SNS output_path (*.nxs.h5)",
            ));
        }
    }

    let detector = detector_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();
    let clustering = clustering_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();
    let extraction = extraction_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();

    let params = processing.selection.params;
    let algo = processing.selection.algorithm;

    let reader = Tpx3FileReader::open(path)
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?
        .with_config(detector.clone());

    if !collect && !processing.time_ordered {
        return Err(PyValueError::new_err(
            "Streaming mode (collect=False) requires time_ordered=True; set collect=True to return a full batch with time_ordered=False",
        ));
    }

    if collect
        && (processing.out_of_core.enabled == Some(true) || processing.out_of_core.has_overrides())
    {
        return Err(PyValueError::new_err(
            "out_of_core is only supported when collect=False",
        ));
    }

    // Reject SNS output early when time_ordered=False — the SNS format
    // requires per-pulse TDC timestamps which are only available in the
    // time-ordered streaming path.
    if let Some(ref output_path) = processing.output_path {
        if !processing.time_ordered && detect_hdf5_format(output_path) == "sns" {
            return Err(PyValueError::new_err(
                "SNS NXsnsevent output (*.nxs.h5) requires time_ordered=True \
                 for per-pulse TDC timestamps",
            ));
        }
    }

    if collect {
        // When time_ordered=True and an HDF5 output path is given, stream
        // per-pulse to preserve pulse timestamps in event_time_zero/event_index.
        let hdf5_output = processing
            .output_path
            .as_deref()
            .filter(|_| processing.time_ordered);

        let mut already_written = false;
        let neutrons = if let Some(output_path) = hdf5_output {
            // Stream per-pulse: cluster each pulse separately and write to
            // HDF5 with the correct tdc_timestamp_25ns.
            let stream = reader
                .stream_time_ordered_events()
                .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
            let n = if detect_hdf5_format(output_path) == "sns" {
                collect_and_write_sns_neutrons(
                    stream,
                    algo,
                    &clustering,
                    &extraction,
                    &params,
                    output_path,
                    extraction.super_resolution_factor,
                    processing.proton_charge,
                )?
            } else {
                collect_and_write_nexus_neutrons(
                    stream,
                    algo,
                    &clustering,
                    &extraction,
                    &params,
                    output_path,
                    extraction.super_resolution_factor,
                    detector.detector_dimensions(),
                )?
            };
            already_written = true;
            n
        } else if processing.time_ordered {
            let stream = reader
                .stream_time_ordered()
                .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
            cluster_and_extract_stream(stream, algo, &clustering, &extraction, &params)
                .map_err(|err| PyRuntimeError::new_err(err.to_string()))?
        } else {
            let (mut batch, pulse_starts) = reader
                .read_batch_with_pulse_starts()
                .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
            cluster_and_extract_pulses(
                &mut batch,
                &pulse_starts,
                algo,
                &clustering,
                &extraction,
                &params,
            )
            .map_err(|err| PyRuntimeError::new_err(err.to_string()))?
        };

        // Write HDF5 if output_path was specified (skip if already written
        // by the per-pulse SNS path above).
        if let Some(ref output_path) = processing.output_path {
            if !already_written {
                write_neutrons_hdf5(
                    output_path,
                    &neutrons,
                    extraction.super_resolution_factor,
                    detector.detector_dimensions(),
                )?;
            }
        }

        let batch = PyNeutronBatch {
            batch: Some(neutrons),
            metadata: BatchMetadata {
                detector,
                clustering: Some(clustering),
                extraction: Some(extraction),
                algorithm: Some(processing.selection.name),
                source_path: Some(path.to_string()),
                time_ordered: processing.time_ordered,
            },
        };
        Ok(Py::new(py, batch)?.into_any())
    } else {
        let stream = build_neutron_stream(
            &reader,
            algo,
            &clustering,
            &extraction,
            &params,
            &processing.out_of_core,
        )?;

        let stream = PyNeutronBatchStream {
            stream,
            metadata: BatchMetadata {
                detector,
                clustering: Some(clustering),
                extraction: Some(extraction),
                algorithm: Some(processing.selection.name),
                source_path: Some(path.to_string()),
                time_ordered: true,
            },
        };
        Ok(Py::new(py, stream)?.into_any())
    }
}

#[pyfunction]
#[pyo3(signature = (batch, clustering_config=None, extraction_config=None, **kwargs))]
/// Cluster each pulse of a `HitBatch` separately and extract neutrons.
/// Cluster IDs written to the hits are unique across the batch.
fn cluster_hits(
    mut batch: PyRefMut<'_, PyHitBatch>,
    clustering_config: Option<PyRef<'_, PyClusteringConfig>>,
    extraction_config: Option<PyRef<'_, PyExtractionConfig>>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<PyNeutronBatch> {
    warn_unknown_kwargs(kwargs, &[ALGORITHM_KWARGS, &["output_path"]])?;
    let selection = parse_algorithm_kwargs(kwargs)?;
    let output_path = parse_output_path(kwargs)?;
    if let Some(ref path) = output_path {
        reject_sns_output(path)?;
    }

    let clustering = clustering_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();
    let extraction = extraction_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();

    let params = selection.params;
    let algo = selection.algorithm;

    let PyHitBatch {
        batch: hits,
        pulse_starts,
        ..
    } = &mut *batch;
    let hits = hits
        .as_mut()
        .ok_or_else(|| PyValueError::new_err("HitBatch data has already been moved"))?;

    let neutrons =
        cluster_and_extract_pulses(hits, pulse_starts, algo, &clustering, &extraction, &params)
            .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;

    if let Some(ref path) = output_path {
        write_neutrons_hdf5(
            path,
            &neutrons,
            extraction.super_resolution_factor,
            batch.metadata.detector.detector_dimensions(),
        )?;
    }

    Ok(PyNeutronBatch {
        batch: Some(neutrons),
        metadata: BatchMetadata {
            detector: batch.metadata.detector.clone(),
            clustering: Some(clustering),
            extraction: Some(extraction),
            algorithm: Some(selection.name),
            source_path: batch.metadata.source_path.clone(),
            time_ordered: batch.metadata.time_ordered,
        },
    })
}

#[pyfunction]
#[pyo3(signature = (path, detector_config=None, clustering_config=None, extraction_config=None, **kwargs))]
/// Stream TPX3 neutrons in pulse-bounded batches.
/// Out-of-core kwargs: `out_of_core=True`, `memory_fraction=0.5`, `memory_budget_bytes`,
/// `parallelism`, `queue_depth`, `async_io`.
fn stream_tpx3_neutrons(
    path: &str,
    detector_config: Option<PyRef<'_, PyDetectorConfig>>,
    clustering_config: Option<PyRef<'_, PyClusteringConfig>>,
    extraction_config: Option<PyRef<'_, PyExtractionConfig>>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<PyNeutronBatchStream> {
    warn_unknown_kwargs(
        kwargs,
        &[ALGORITHM_KWARGS, OUT_OF_CORE_KWARGS, &["output_path"]],
    )?;
    let selection = parse_algorithm_kwargs(kwargs)?;
    let output_path = parse_output_path(kwargs)?;
    let out_of_core = parse_out_of_core_kwargs(kwargs)?;
    if output_path.is_some() {
        return Err(PyValueError::new_err(
            "output_path is not supported in streaming mode; use process_tpx3_neutrons(collect=True, output_path=...) instead",
        ));
    }

    let detector = detector_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();
    let clustering = clustering_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();
    let extraction = extraction_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();

    let params = selection.params;
    let algo = selection.algorithm;

    let reader = Tpx3FileReader::open(path)
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?
        .with_config(detector.clone());

    let stream = build_neutron_stream(
        &reader,
        algo,
        &clustering,
        &extraction,
        &params,
        &out_of_core,
    )?;

    Ok(PyNeutronBatchStream {
        stream,
        metadata: BatchMetadata {
            detector,
            clustering: Some(clustering),
            extraction: Some(extraction),
            algorithm: Some(selection.name),
            source_path: Some(path.to_string()),
            time_ordered: true,
        },
    })
}

#[pyfunction]
#[pyo3(signature = (path, detector_config=None))]
fn stream_tpx3_hits(
    path: &str,
    detector_config: Option<PyRef<'_, PyDetectorConfig>>,
) -> PyResult<PyHitBatchStream> {
    let detector = detector_config
        .as_ref()
        .map(|cfg| cfg.inner.clone())
        .unwrap_or_default();

    let reader = Tpx3FileReader::open(path)
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?
        .with_config(detector.clone());

    let stream = reader
        .stream_time_ordered()
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;

    Ok(PyHitBatchStream {
        stream,
        metadata: BatchMetadata {
            detector,
            clustering: None,
            extraction: None,
            algorithm: None,
            source_path: Some(path.to_string()),
            time_ordered: true,
        },
    })
}

#[pyfunction]
#[pyo3(signature = (path, bank="bank100", start=0, count=None, pixel_id_offset=None, width=512, height=512))]
/// Read SNS NeXus bank events; non-bank100 banks need `pixel_id_offset`.
/// Keys: `event_id`, `x`, `y`, `tof_ns`, `pulse_time_ns` (Unix epoch if recorded), `bank`,
/// `start`, `total_events`.
#[allow(clippy::too_many_arguments)] // keyword arguments on the Python side
fn read_sns_events(
    py: Python<'_>,
    path: &str,
    bank: &str,
    start: u64,
    count: Option<u64>,
    pixel_id_offset: Option<u32>,
    width: u32,
    height: u32,
) -> PyResult<PyObject> {
    let pixel_id_offset = match pixel_id_offset {
        Some(offset) => offset,
        None if bank == "bank100" => 1_000_000,
        None => {
            return Err(PyValueError::new_err(format!(
                "pixel_id_offset is required for bank {bank:?} (only bank100 has a default of 1_000_000)"
            )))
        }
    };
    let config = SnsBankConfig {
        name: bank.to_string(),
        pixel_id_offset,
        width,
        height,
        gap_columns: Vec::new(),
        gap_rows: Vec::new(),
    };

    let reader =
        SnsEventReader::open(path).map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    let events = reader
        .read_events(&config, start, count)
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;

    let dict = PyDict::new(py);
    dict.set_item("bank", events.bank)?;
    dict.set_item("start", events.start)?;
    dict.set_item("total_events", events.total_events)?;
    dict.set_item("event_id", PyArray1::from_vec(py, events.event_id))?;
    dict.set_item("x", PyArray1::from_vec(py, events.x))?;
    dict.set_item("y", PyArray1::from_vec(py, events.y))?;
    dict.set_item("tof_ns", PyArray1::from_vec(py, events.tof_ns))?;
    dict.set_item(
        "pulse_time_ns",
        PyArray1::from_vec(py, events.pulse_time_ns),
    )?;
    Ok(dict.into_any().unbind())
}

#[pyfunction]
/// Summarize an SNS NeXus file: `banks` (name to `events`/`pulses`) and metadata, `None` if absent:
/// `run_number`, `experiment_identifier`, `start_time`, `end_time`, `title`, `duration_s`,
/// `proton_charge_pc`.
fn sns_file_info(py: Python<'_>, path: &str) -> PyResult<PyObject> {
    let reader =
        SnsEventReader::open(path).map_err(|err| PyRuntimeError::new_err(err.to_string()))?;

    let banks = PyDict::new(py);
    for bank in reader.banks() {
        let entry = PyDict::new(py);
        entry.set_item("events", bank.event_count)?;
        entry.set_item("pulses", bank.pulse_count)?;
        banks.set_item(&bank.name, entry)?;
    }

    let meta = reader.metadata();
    let dict = PyDict::new(py);
    dict.set_item("banks", banks)?;
    dict.set_item("run_number", meta.run_number)?;
    dict.set_item("experiment_identifier", meta.experiment_identifier)?;
    dict.set_item("start_time", meta.start_time)?;
    dict.set_item("end_time", meta.end_time)?;
    dict.set_item("title", meta.title)?;
    dict.set_item("duration_s", meta.duration_s)?;
    dict.set_item("proton_charge_pc", meta.proton_charge_pc)?;
    Ok(dict.into_any().unbind())
}

#[pymodule]
fn rustpix(_py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyDetectorConfig>()?;
    m.add_class::<PyClusteringConfig>()?;
    m.add_class::<PyExtractionConfig>()?;
    m.add_class::<PyHitBatch>()?;
    m.add_class::<PyNeutronBatch>()?;
    m.add_class::<PyHitBatchStream>()?;
    m.add_class::<PyNeutronBatchStream>()?;

    m.add_function(wrap_pyfunction!(read_tpx3_hits, m)?)?;
    m.add_function(wrap_pyfunction!(read_sns_events, m)?)?;
    m.add_function(wrap_pyfunction!(sns_file_info, m)?)?;
    m.add_function(wrap_pyfunction!(process_tpx3_neutrons, m)?)?;
    m.add_function(wrap_pyfunction!(cluster_hits, m)?)?;
    m.add_function(wrap_pyfunction!(stream_tpx3_neutrons, m)?)?;
    m.add_function(wrap_pyfunction!(stream_tpx3_hits, m)?)?;
    Ok(())
}

/// Detect output format from file path extension (case-insensitive).
fn detect_hdf5_format(path: &str) -> &'static str {
    if path.to_ascii_lowercase().ends_with(".nxs.h5") {
        "sns"
    } else {
        "nexus"
    }
}

/// Stream per-pulse events, cluster each pulse, write to SNS HDF5, and collect
/// all neutrons into a single batch for return to Python.
#[allow(clippy::too_many_arguments)]
fn collect_and_write_sns_neutrons(
    stream: TimeOrderedEventStream,
    algo: ClusteringAlgorithm,
    clustering: &ClusteringConfig,
    extraction: &ExtractionConfig,
    params: &AlgorithmParams,
    output_path: &str,
    super_resolution_factor: f64,
    proton_charge: Option<f64>,
) -> PyResult<NeutronBatch> {
    let path = std::path::Path::new(output_path);
    let now = iso8601_now();
    let run_meta = SnsRunMetadata {
        run_number: 0,
        experiment_identifier: String::new(),
        start_time: now,
        end_time: None,
        duration: None,
        proton_charge,
        title: None,
    };
    let mut options = SnsWriteOptions::venus_defaults(run_meta);
    options.super_resolution_factor = super_resolution_factor;

    let mut sink = SnsEventSink::create(path, options)
        .map_err(|e| PyRuntimeError::new_err(format!("Failed to create SNS HDF5: {e}")))?;

    let mut all_neutrons = NeutronBatch::default();
    for event in stream {
        let tdc_ts = event.tdc_timestamp_25ns;
        let mut hits = event.hits;
        let neutrons = cluster_and_extract_batch(&mut hits, algo, clustering, extraction, params)
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        all_neutrons.append(&neutrons);
        let event_batch = NeutronEventBatch {
            tdc_timestamp_25ns: tdc_ts,
            neutrons,
        };
        sink.write_neutrons(0, &event_batch)
            .map_err(|e| PyRuntimeError::new_err(format!("Failed writing SNS neutrons: {e}")))?;
    }

    sink.finalize()
        .map_err(|e| PyRuntimeError::new_err(format!("Failed to finalize SNS HDF5: {e}")))?;

    Ok(all_neutrons)
}

/// Stream per-pulse events, cluster each pulse, write to generic NeXus HDF5,
/// and collect all neutrons into a single batch for return to Python.
#[allow(clippy::too_many_arguments, clippy::cast_possible_truncation)]
fn collect_and_write_nexus_neutrons(
    stream: TimeOrderedEventStream,
    algo: ClusteringAlgorithm,
    clustering: &ClusteringConfig,
    extraction: &ExtractionConfig,
    params: &AlgorithmParams,
    output_path: &str,
    super_resolution_factor: f64,
    detector_dims: (usize, usize),
) -> PyResult<NeutronBatch> {
    let path = std::path::Path::new(output_path);
    let options = NeutronWriteOptions {
        x_size: detector_dims.0 as u32,
        y_size: detector_dims.1 as u32,
        super_resolution_factor,
        chunk_events: 100_000,
        compression: Some(1),
        shuffle: true,
        flight_path_m: None,
        tof_offset_ns: None,
        energy_axis_kind: Some("tof".to_string()),
        include_xy: true,
        include_tot: true,
        include_chip_id: true,
        include_n_hits: true,
    };

    let mut sink = Hdf5NeutronSink::create(path, options)
        .map_err(|e| PyRuntimeError::new_err(format!("Failed to create HDF5: {e}")))?;

    let mut all_neutrons = NeutronBatch::default();
    for event in stream {
        let tdc_ts = event.tdc_timestamp_25ns;
        let mut hits = event.hits;
        let neutrons = cluster_and_extract_batch(&mut hits, algo, clustering, extraction, params)
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        all_neutrons.append(&neutrons);
        let event_batch = NeutronEventBatch {
            tdc_timestamp_25ns: tdc_ts,
            neutrons,
        };
        sink.write_neutrons(&event_batch)
            .map_err(|e| PyRuntimeError::new_err(format!("Failed writing neutrons: {e}")))?;
    }

    drop(sink);
    Ok(all_neutrons)
}

/// Errors on `*.nxs.h5` paths, which need per-pulse TDC timestamps a `NeutronBatch` lacks.
fn reject_sns_output(output_path: &str) -> PyResult<()> {
    if detect_hdf5_format(output_path) == "sns" {
        return Err(PyValueError::new_err(
            "SNS NXsnsevent output (*.nxs.h5) requires per-pulse TDC timestamps \
             which are not available in this code path. Use \
             process_tpx3_neutrons(collect=True, time_ordered=True) for SNS export, \
             or use a .h5 extension for generic NeXus output.",
        ));
    }
    Ok(())
}

/// Write a `NeutronBatch` to a generic NeXus HDF5 file.
/// Errors on `*.nxs.h5` paths: SNS output needs per-pulse TDC timestamps this batch lacks.
fn write_neutrons_hdf5(
    output_path: &str,
    neutrons: &NeutronBatch,
    super_resolution_factor: f64,
    detector_dims: (usize, usize),
) -> PyResult<()> {
    let path = std::path::Path::new(output_path);
    reject_sns_output(output_path)?;

    let event_batch = NeutronEventBatch {
        tdc_timestamp_25ns: 0,
        neutrons: neutrons.clone(),
    };

    #[allow(clippy::cast_possible_truncation)]
    let options = NeutronWriteOptions {
        x_size: detector_dims.0 as u32,
        y_size: detector_dims.1 as u32,
        super_resolution_factor,
        chunk_events: 100_000,
        compression: Some(1),
        shuffle: true,
        flight_path_m: None,
        tof_offset_ns: None,
        energy_axis_kind: Some("tof".to_string()),
        include_xy: true,
        include_tot: true,
        include_chip_id: true,
        include_n_hits: true,
    };
    let mut sink = Hdf5NeutronSink::create(path, options)
        .map_err(|e| PyRuntimeError::new_err(format!("Failed to create HDF5: {e}")))?;
    sink.write_neutrons(&event_batch)
        .map_err(|e| PyRuntimeError::new_err(format!("Failed writing neutrons: {e}")))?;
    drop(sink);

    Ok(())
}

/// Generate an ISO 8601 UTC timestamp for the current time.
fn iso8601_now() -> String {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs();
    let days = total_secs / 86400;
    let rem = total_secs % 86400;
    let hours = rem / 3600;
    let minutes = (rem % 3600) / 60;
    let seconds = rem % 60;
    // Days since Unix epoch → approximate date (correct for 1970–2099).
    let mut y = 1970i64;
    let mut d = i64::try_from(days).unwrap_or(0);
    loop {
        let year_days = if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
            366
        } else {
            365
        };
        if d < year_days {
            break;
        }
        d -= year_days;
        y += 1;
    }
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let month_days: [i64; 12] = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut m = 0usize;
    for (i, &md) in month_days.iter().enumerate() {
        if d < md {
            m = i;
            break;
        }
        d -= md;
    }
    format!(
        "{y:04}-{:02}-{:02}T{hours:02}:{minutes:02}:{seconds:02}Z",
        m + 1,
        d + 1,
    )
}

struct AlgorithmSelection {
    name: String,
    algorithm: ClusteringAlgorithm,
    params: AlgorithmParams,
}

struct ProcessingKwargs {
    selection: AlgorithmSelection,
    time_ordered: bool,
    output_path: Option<String>,
    proton_charge: Option<f64>,
    out_of_core: OutOfCoreKwargs,
}

struct OutOfCoreKwargs {
    enabled: Option<bool>,
    memory_fraction: Option<f64>,
    memory_budget_bytes: Option<usize>,
    parallelism: Option<usize>,
    queue_depth: Option<usize>,
    async_io: Option<bool>,
}

impl OutOfCoreKwargs {
    fn has_overrides(&self) -> bool {
        self.memory_fraction.is_some()
            || self.memory_budget_bytes.is_some()
            || self.parallelism.is_some()
            || self.queue_depth.is_some()
            || self.async_io.is_some()
    }

    fn resolve_enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    fn validate(&self) -> PyResult<()> {
        if self.enabled == Some(false) && self.has_overrides() {
            return Err(PyValueError::new_err(
                "out_of_core must be enabled to use out-of-core options",
            ));
        }
        if let Some(threads) = self.parallelism {
            if threads == 0 {
                return Err(PyValueError::new_err("parallelism must be >= 1"));
            }
        }
        if let Some(depth) = self.queue_depth {
            if depth == 0 {
                return Err(PyValueError::new_err("queue_depth must be >= 1"));
            }
        }
        Ok(())
    }

    fn to_config(&self) -> OutOfCoreConfig {
        let mut memory = OutOfCoreConfig::default();
        if let Some(fraction) = self.memory_fraction {
            memory = memory.with_memory_fraction(fraction);
        }
        if let Some(bytes) = self.memory_budget_bytes {
            memory = memory.with_memory_budget_bytes(bytes);
        }
        if let Some(threads) = self.parallelism {
            memory = memory.with_parallelism(threads);
        }
        if let Some(depth) = self.queue_depth {
            memory = memory.with_queue_depth(depth);
        }
        if let Some(async_io) = self.async_io {
            memory = memory.with_async_io(async_io);
        }
        memory
    }
}

const ALGORITHM_KWARGS: &[&str] = &[
    "algorithm",
    "abs_scan_interval",
    "dbscan_min_points",
    "grid_cell_size",
];
const OUT_OF_CORE_KWARGS: &[&str] = &[
    "out_of_core",
    "memory_fraction",
    "memory_budget_bytes",
    "parallelism",
    "queue_depth",
    "async_io",
];

/// Warns with `FutureWarning` for each keyword argument not in `groups`; such arguments are ignored.
fn warn_unknown_kwargs(kwargs: Option<&Bound<'_, PyDict>>, groups: &[&[&str]]) -> PyResult<()> {
    let Some(kwargs) = kwargs else {
        return Ok(());
    };
    let py = kwargs.py();
    for key in kwargs.keys() {
        let key: String = key.extract()?;
        if groups.iter().any(|group| group.contains(&key.as_str())) {
            continue;
        }
        let message = std::ffi::CString::new(format!(
            "unexpected keyword argument '{key}' is ignored; it will raise TypeError in the next major release"
        ))?;
        PyErr::warn(py, &py.get_type::<PyFutureWarning>(), &message, 1)?;
    }
    Ok(())
}

fn extract_kwarg<'py, T: FromPyObject<'py>>(
    kwargs: &Bound<'py, PyDict>,
    key: &str,
) -> PyResult<Option<T>> {
    match kwargs.get_item(key)? {
        Some(value) => Ok(Some(value.extract()?)),
        None => Ok(None),
    }
}

fn parse_algorithm_kwargs(kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<AlgorithmSelection> {
    let mut params = AlgorithmParams::default();
    let mut name = "abs".to_string();

    if let Some(kwargs) = kwargs {
        if let Some(value) = extract_kwarg::<String>(kwargs, "algorithm")? {
            name = value;
        }
        if let Some(value) = extract_kwarg::<usize>(kwargs, "abs_scan_interval")? {
            params.abs_scan_interval = value;
        }
        if let Some(value) = extract_kwarg::<usize>(kwargs, "dbscan_min_points")? {
            params.dbscan_min_points = value;
        }
        if let Some(value) = extract_kwarg::<usize>(kwargs, "grid_cell_size")? {
            params.grid_cell_size = value;
        }
    }

    let normalized = name.to_ascii_lowercase();
    let algorithm = parse_algorithm(&normalized)?;

    Ok(AlgorithmSelection {
        name: normalized,
        algorithm,
        params,
    })
}

fn parse_output_path(kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Option<String>> {
    if let Some(kwargs) = kwargs {
        extract_kwarg::<String>(kwargs, "output_path")
    } else {
        Ok(None)
    }
}

fn parse_out_of_core_kwargs(kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<OutOfCoreKwargs> {
    let mut enabled = None;
    let mut memory_fraction = None;
    let mut memory_budget_bytes = None;
    let mut parallelism = None;
    let mut queue_depth = None;
    let mut async_io = None;

    if let Some(kwargs) = kwargs {
        if let Some(value) = extract_kwarg::<bool>(kwargs, "out_of_core")? {
            enabled = Some(value);
        }
        if let Some(value) = extract_kwarg::<f64>(kwargs, "memory_fraction")? {
            memory_fraction = Some(value);
        }
        if let Some(value) = extract_kwarg::<usize>(kwargs, "memory_budget_bytes")? {
            memory_budget_bytes = Some(value);
        }
        if let Some(value) = extract_kwarg::<usize>(kwargs, "parallelism")? {
            parallelism = Some(value);
        }
        if let Some(value) = extract_kwarg::<usize>(kwargs, "queue_depth")? {
            queue_depth = Some(value);
        }
        if let Some(value) = extract_kwarg::<bool>(kwargs, "async_io")? {
            async_io = Some(value);
        }
    }

    Ok(OutOfCoreKwargs {
        enabled,
        memory_fraction,
        memory_budget_bytes,
        parallelism,
        queue_depth,
        async_io,
    })
}

fn parse_processing_kwargs(kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<ProcessingKwargs> {
    let selection = parse_algorithm_kwargs(kwargs)?;
    let output_path = parse_output_path(kwargs)?;
    let out_of_core = parse_out_of_core_kwargs(kwargs)?;

    let mut time_ordered = true;
    let mut proton_charge = None;
    if let Some(kwargs) = kwargs {
        proton_charge = extract_kwarg::<Option<f64>>(kwargs, "proton_charge")?.flatten();
        if let Some(value) = extract_kwarg::<bool>(kwargs, "time_ordered")? {
            time_ordered = value;
        }
    }

    Ok(ProcessingKwargs {
        selection,
        time_ordered,
        output_path,
        proton_charge,
        out_of_core,
    })
}

fn build_neutron_stream(
    reader: &Tpx3FileReader,
    algo: ClusteringAlgorithm,
    clustering: &ClusteringConfig,
    extraction: &ExtractionConfig,
    params: &AlgorithmParams,
    out_of_core: &OutOfCoreKwargs,
) -> PyResult<NeutronStream> {
    out_of_core.validate()?;
    let use_out_of_core = out_of_core.resolve_enabled();

    if use_out_of_core {
        let memory = out_of_core.to_config();
        let stream =
            out_of_core_neutron_stream(reader, algo, clustering, extraction, params, &memory)
                .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
        Ok(Box::new(stream.map(|result| {
            result
                .map(|batch| batch.neutrons)
                .map_err(|err| err.to_string())
        })))
    } else {
        let stream = reader
            .stream_time_ordered()
            .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
        let stream = cluster_and_extract_stream_iter(
            stream,
            algo,
            clustering.clone(),
            extraction.clone(),
            params.clone(),
        );
        Ok(Box::new(
            stream.map(|result| result.map_err(|err| err.to_string())),
        ))
    }
}

fn parse_algorithm(name: &str) -> PyResult<ClusteringAlgorithm> {
    match name.to_ascii_lowercase().as_str() {
        "abs" => Ok(ClusteringAlgorithm::Abs),
        "dbscan" => Ok(ClusteringAlgorithm::Dbscan),
        "grid" => Ok(ClusteringAlgorithm::Grid),
        _ => Err(PyValueError::new_err(format!(
            "Unknown algorithm '{}'. Expected one of: abs, dbscan, grid",
            name
        ))),
    }
}

fn detector_config_to_dict(py: Python<'_>, config: &DetectorConfig) -> PyResult<PyObject> {
    let dict = PyDict::new(py);
    dict.set_item("tdc_frequency_hz", config.tdc_frequency_hz)?;
    #[allow(deprecated)]
    dict.set_item(
        "enable_missing_tdc_correction",
        config.enable_missing_tdc_correction,
    )?;
    dict.set_item("chip_size_x", config.chip_size_x)?;
    dict.set_item("chip_size_y", config.chip_size_y)?;

    let transforms: Vec<(i32, i32, i32, i32, i32, i32)> = config
        .chip_transforms
        .iter()
        .map(|t| (t.a, t.b, t.c, t.d, t.tx, t.ty))
        .collect();
    dict.set_item("chip_transforms", transforms)?;
    Ok(dict.into_any().unbind())
}

fn clustering_config_to_dict(py: Python<'_>, config: &ClusteringConfig) -> PyResult<PyObject> {
    let dict = PyDict::new(py);
    dict.set_item("radius", config.radius)?;
    dict.set_item("temporal_window_ns", config.temporal_window_ns)?;
    dict.set_item("min_cluster_size", config.min_cluster_size)?;
    dict.set_item("max_cluster_size", config.max_cluster_size)?;
    Ok(dict.into_any().unbind())
}

fn extraction_config_to_dict(py: Python<'_>, config: &ExtractionConfig) -> PyResult<PyObject> {
    let dict = PyDict::new(py);
    dict.set_item("super_resolution_factor", config.super_resolution_factor)?;
    dict.set_item("weighted_by_tot", config.weighted_by_tot)?;
    dict.set_item("min_tot_threshold", config.min_tot_threshold)?;
    Ok(dict.into_any().unbind())
}

/// Imports `pyarrow`; called before a batch gives up its buffers, so a missing import keeps them.
fn import_pyarrow(py: Python<'_>) -> PyResult<Bound<'_, PyModule>> {
    PyModule::import(py, "pyarrow").map_err(|err| {
        PyImportError::new_err(format!(
            "pyarrow is required for to_arrow (import failed: {err})"
        ))
    })
}

fn pyarrow_table_from_numpy(
    py: Python<'_>,
    pyarrow: &Bound<'_, PyModule>,
    arrays: &[PyObject],
    names: &[&str],
) -> PyResult<PyObject> {
    let array_fn = pyarrow.getattr("array")?;

    let mut arrow_arrays = Vec::with_capacity(arrays.len());
    for array in arrays {
        arrow_arrays.push(array_fn.call1((array,))?);
    }

    let arrays_list = PyList::new(py, arrow_arrays)?;
    let names_list = PyList::new(py, names)?;
    let table = pyarrow
        .getattr("Table")?
        .getattr("from_arrays")?
        .call((arrays_list, names_list), None)?;
    Ok(table.into_any().unbind())
}
