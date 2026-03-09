use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    AccountView, ProgramResult,
};
use pinocchio_token::instructions::{CloseAccount, Transfer};

use crate::state::Escrow;

pub fn process_cancel_instruction(accounts: &[AccountView]) -> ProgramResult {
    let [maker, mint_a, escrow_account, escrow_ata, maker_ata, _token_program, ..] = accounts
    else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };

    if !maker.is_signer() {
        return Err(ProgramError::MissingRequiredSignature);
    }

    if !escrow_account.owned_by(&crate::ID) {
        return Err(ProgramError::InvalidAccountOwner);
    }

    let state = unsafe { &*(escrow_account.borrow_unchecked().as_ptr() as *const Escrow) };

    if state.maker() != maker.address() {
        return Err(ProgramError::InvalidAccountData);
    }
    if state.mint_a() != mint_a.address() {
        return Err(ProgramError::InvalidAccountData);
    }

    let bump_bytes = [state.bump];
    let signer_seeds = [
        Seed::from(b"escrow"),
        Seed::from(state.maker_raw()),
        Seed::from(bump_bytes.as_ref()),
    ];
    let signer = Signer::from(&signer_seeds);

    Transfer {
        from: escrow_ata,
        to: maker_ata,
        authority: escrow_account,
        amount: state.amount_to_give(),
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
