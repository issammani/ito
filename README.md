# ito

An adaptive, self-organizing filesystem written in Rust.

Ito explores two ideas:

- **Entropy-aware storage:** adapting the physical representation of data to its statistical properties.
- **Self-organizing storage:** adapting the physical placement of data to observed access patterns.

The goal is to explore how a filesystem can improve its storage efficiency and access performance over time without application intervention.

## Principles

- Dependency-free core.
- `no_std` compatibility.
- No unsafe code.
- Simplicity before optimization.
- Measurable improvements.

## Status

Experimental. Not suitable for storing important data.

## License

MIT.