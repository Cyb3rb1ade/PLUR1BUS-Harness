//! How a table is searched by vector (Ü111).
//!
//! A table that came from the plugin can bring a compressed vector index. Such an index keeps each vector
//! only roughly, and where it covers all rows a search answers with the distances to those rough vectors: a
//! card had a score of 0.63 to 0.82 against its own text, so no text was ever found to be stored already, and
//! up to four in ten of the nearest cards were others. The index also applies a limit on the distance to
//! its own numbers, so asking for exact ones afterwards does not bring back what it left out.
//!
//! So no search uses such an index. It compares the stored vectors of all rows, as in the engine's own
//! tables, which have none. With 10,000 cards that takes as long as the index does.
use super::{backend_error, StoreError};
use lancedb::{query::VectorQuery, Table};

/// The rows of `table` by the squared L2 distance of their stored vectors to `vector`.
pub(super) fn nearest(table: &Table, vector: Vec<f32>) -> Result<VectorQuery, StoreError> {
    let query = table.vector_search(vector).map_err(backend_error)?;
    Ok(query.bypass_vector_index())
}
