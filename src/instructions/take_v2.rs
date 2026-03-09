use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    AccountView, ProgramResult,
};
use pinocchio_token::instructions::{CloseAccount, Transfer};
use wincode::ZeroCopy;

use crate::state::EscrowV2;

pub fn process_take_v2_instruction(accounts: &[AccountView]) -> ProgramResult {
    let [taker, maker, mint_a, mint_b, escrow_account, escrow_ata, taker_ata_a, taker_ata_b, maker_ata_b, _token_program, ..] =
        accounts
    else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };

    if !taker.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }

    if !escrow_account.owned_by(&crate::ID) {
        return Err(ProgramError::InvalidAccountOwner);
    }

    let data = unsafe { escrow_account.borrow_unchecked() };
    let state = EscrowV2::from_bytes(data).map_err(|_| ProgramError::InvalidAccountData)?;

    if state.maker() != maker.address() {
        return Err(ProgramError::InvalidAccountData);
    }
    if state.mint_a() != mint_a.address() {
        return Err(ProgramError::InvalidAccountData);
    }
    if state.mint_b() != mint_b.address() {
        return Err(ProgramError::InvalidAccountData);
    }

    let bump_bytes = [state.bump];
    let amount_to_receive = state.amount_to_receive();
    let amount_to_give = state.amount_to_give();
    let maker_raw = *state.maker_raw();

    let signer_seeds = [
        Seed::from(b"escrow"),
        Seed::from(maker_raw.as_ref()),
        Seed::from(bump_bytes.as_ref()),
    ];
    let signer = Signer::from(&signer_seeds);

    Transfer {
        from: taker_ata_b,
        to: maker_ata_b,
        authority: taker,
        amount: amount_to_receive,
    }
    .invoke()?;

    Transfer {
        from: escrow_ata,
        to: taker_ata_a,
        authority: escrow_account,
        amount: amount_to_give,
    }
    .invoke_signed(&[signer.clone()])?;

    CloseAccount {
        account: escrow_ata,
        destination: maker,
        authority: escrow_account,
    }
    .invoke_signed(&[signer])?;

    let escrow_lamports = escrow_account.lamports();
    escrow_account.set_lamports(0);
    maker.set_lamports(maker.lamports() + escrow_lamports);
    unsafe { escrow_account.close_unchecked() };

    Ok(())
}
