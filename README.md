# Pinocchio Escrow

A native Solana token escrow program built with [Pinocchio](https://github.com/anza-xyz/pinocchio). No Anchor, no Borsh just raw account manipulation with minimal compute overhead.

The program supports two-party token swaps: a maker locks tokens into a vault and specifies what they want in return. A taker fulfills the trade by sending the requested tokens, receiving the vault contents. Either party can cancel before the trade is taken.

## How it works

```mermaid
sequenceDiagram
    participant Maker
    participant Escrow PDA
    participant Vault (ATA)
    participant Taker

    Note over Maker, Vault (ATA): Make
    Maker->>Escrow PDA: Create escrow account (state)
    Maker->>Vault (ATA): Create vault ATA (owned by escrow PDA)
    Maker->>Vault (ATA): Transfer amount_to_give of mint_a

    alt Take (happy path)
        Note over Maker, Taker: Take
        Taker->>Maker: Transfer amount_to_receive of mint_b
        Vault (ATA)->>Taker: Transfer amount_to_give of mint_a
        Vault (ATA)->>Maker: Close vault (rent to maker)
        Escrow PDA->>Maker: Close escrow (rent to maker)
    else Cancel
        Note over Maker, Vault (ATA): Cancel
        Vault (ATA)->>Maker: Transfer amount_to_give of mint_a back
        Vault (ATA)->>Maker: Close vault (rent to maker)
        Escrow PDA->>Maker: Close escrow (rent to maker)
    end
```

## State layout

The escrow PDA is derived from `["escrow", maker_pubkey, bump]` and stores 113 bytes:

| Field             | Type      | Offset | Size |
|-------------------|-----------|--------|------|
| maker             | `[u8;32]` | 0      | 32   |
| mint_a            | `[u8;32]` | 32     | 32   |
| mint_b            | `[u8;32]` | 64     | 32   |
| amount_to_receive | `[u8;8]`  | 96     | 8    |
| amount_to_give    | `[u8;8]`  | 104    | 8    |
| bump              | `u8`      | 112    | 1    |

All multi-byte integers are little-endian. The struct is `#[repr(C)]` with no padding.

## Instructions

### Make (discriminator `0`)

Creates the escrow, initializes the vault ATA (owned by the escrow PDA), and transfers `amount_to_give` of mint_a from the maker into the vault.

**Accounts:**

| #  | Account            | Signer | Writable |
|----|--------------------|--------|----------|
| 0  | maker              | yes    | yes      |
| 1  | mint_a             | no     | yes      |
| 2  | mint_b             | no     | yes      |
| 3  | escrow (PDA)       | no     | yes      |
| 4  | maker_ata_a        | no     | yes      |
| 5  | vault (escrow ATA) | no     | yes      |
| 6  | system_program     | no     | no       |
| 7  | token_program      | no     | no       |
| 8  | ata_program        | no     | no       |

**Data:** `[discriminator(1), bump(1), amount_to_receive(8), amount_to_give(8)]` = 18 bytes

### Take (discriminator `1`)

Taker sends `amount_to_receive` of mint_b to the maker, receives `amount_to_give` of mint_a from the vault. Vault and escrow accounts are closed, with rent returned to the maker.

**Accounts:**

| #  | Account            | Signer | Writable |
|----|--------------------|--------|----------|
| 0  | taker              | yes    | yes      |
| 1  | maker              | no     | yes      |
| 2  | mint_a             | no     | no       |
| 3  | mint_b             | no     | no       |
| 4  | escrow (PDA)       | no     | yes      |
| 5  | vault (escrow ATA) | no     | yes      |
| 6  | taker_ata_a        | no     | yes      |
| 7  | taker_ata_b        | no     | yes      |
| 8  | maker_ata_b        | no     | yes      |
| 9  | token_program      | no     | no       |

**Data:** `[discriminator(1)]` = 1 byte

### Cancel (discriminator `2`)

Maker reclaims tokens from the vault. Vault and escrow accounts are closed.

**Accounts:**

| #  | Account            | Signer | Writable |
|----|--------------------|--------|----------|
| 0  | maker              | yes    | yes      |
| 1  | mint_a             | no     | no       |
| 2  | escrow (PDA)       | no     | yes      |
| 3  | vault (escrow ATA) | no     | yes      |
| 4  | maker_ata_a        | no     | yes      |
| 5  | token_program      | no     | no       |

**Data:** `[discriminator(1)]` = 1 byte

## V2 instructions (Wincode deserialization)

Discriminators `3` (MakeV2), `4` (TakeV2), `5` (CancelV2) are functionally identical to V1 but use [Wincode](https://github.com/anza-xyz/wincode) for zero-copy state deserialization instead of manual `unsafe` pointer casts.

The V1 state (`Escrow`) deserializes via raw pointer reinterpretation:

```rust
let data = unsafe { account_info.borrow_unchecked_mut() };
Ok(unsafe { &mut *(data.as_mut_ptr() as *mut Self) })
```

The V2 state (`EscrowV2`) derives `SchemaRead` + `SchemaWrite` and uses `ZeroCopy::from_bytes_mut`:

```rust
#[derive(SchemaRead, SchemaWrite)]
#[wincode(assert_zero_copy)]
#[repr(C)]
pub struct EscrowV2 { ... }

// deserialization:
Self::from_bytes_mut(data).map_err(|_| ProgramError::InvalidAccountData)
```

Both versions produce identical on-chain state (same 113-byte layout). The Wincode version adds compile-time zero-copy safety assertions at the cost of an additional dependency.

## Project structure

```
src/
  lib.rs                  entrypoint + instruction dispatcher
  state/
    escrow.rs             V1 state -- manual unsafe deserialization
    escrow_v2.rs          V2 state -- wincode zero-copy deserialization
  instructions/
    make.rs               V1 make
    take.rs               V1 take
    cancel.rs             V1 cancel
    make_v2.rs            V2 make (wincode)
    take_v2.rs            V2 take (wincode)
    cancel_v2.rs          V2 cancel (wincode)
  tests/
    mod.rs                litesvm integration tests (8 tests)
```

## Build

```bash
cargo build-sbf
```

## Test

```bash
cargo build-sbf && cargo test
```

Tests use [LiteSVM](https://github.com/LiteSVM/litesvm) to run the compiled `.so` against a local SVM. Coverage:

- `test_make` / `test_make_v2` -- create escrow + vault, verify balances
- `test_take` / `test_take_v2` -- fulfill escrow, verify token swap + account closure
- `test_cancel` / `test_cancel_v2` -- maker reclaims tokens, verify account closure
- `test_cancel_fails_for_non_maker` -- authorization check
- `test_id` -- program ID sanity check

## Dependencies

| Crate | Purpose |
|-------|---------|
| `pinocchio` 0.10.2 | Core account model (`AccountView`), entrypoint, CPI |
| `pinocchio-system` 0.5.0 | `CreateAccount` CPI |
| `pinocchio-token` 0.5.0 | SPL Token `Transfer`, `CloseAccount` CPI, `TokenAccount` state |
| `pinocchio-associated-token-account` 0.3.0 | ATA `Create` CPI |
| `pinocchio-pubkey` (git) | `derive_address` for PDA verification |
| `wincode` 0.4.5 | Zero-copy deserialization with derive macros (V2 only) |

Program ID: `4ibrEMW5F6hKnkW4jVedswYv6H6VtwPN6ar6dvXDN1nT`
