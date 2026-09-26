//! Community detection by the hierarchical map equation (Rosvall & Bergstrom, PNAS 105:1118,
//! 2008; PLoS ONE 6(4):e18209, 2011) on undirected weighted graphs.
//!
//! - **Undirected flow, closed form.** A node's visit rate is its weighted degree over the total,
//!   so there is no power iteration and nothing to converge.
//! - **Deterministic without randomness.** Every visit order and every sum follows the node key's
//!   `Ord`, and ties go to the smallest key. The same graph gives the same tree in every process,
//!   whatever order the caller listed it in.
//! - **No hidden limits.** No iteration cap and no improvement threshold: every loop ends because
//!   a strictly decreasing value runs over a finite set.
//! - **Markov time is 1** and is not a parameter.
//!
//! What it does not claim: the hierarchical form is not free of the resolution limit; it reduces
//! it only where the graph really is nested. [`split_disconnected`] restores connectedness, not
//! local optimality.
//!
//! Implemented from the papers only.

mod codelength;
mod detect;
mod graph;
mod hierarchy;
mod optimize;
mod split;
mod tree;
mod two_level;
mod weight;

pub use codelength::codelength;
pub use detect::detect;
pub use graph::{Graph, GraphError};
pub use hierarchy::hierarchical;
pub use split::split_disconnected;
pub use tree::{Module, ModuleTree, TreeError};
pub use two_level::two_level;
pub use weight::{Weight, WeightError};
