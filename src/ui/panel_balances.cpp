#include <imgui.h>

#include <algorithm>

#include "portfolio/collateral.hpp"
#include "portfolio/live_marks.hpp"
#include "portfolio/order_preview.hpp"
#include "ui/app_window.hpp"
#include "ui/asset_lookup.hpp"
#include "ui/panels.hpp"
#include "ui/theme.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {
namespace {

// A label and its amount, the amounts right-aligned in one column so they can be compared.
void balance_row(const char* label, Usd value, const char* tooltip = nullptr) {
    char buf[32];
    ImGui::TextDisabled("%s", label);
    ImGui::SameLine(230.0F);
    slot_text(text_width("-$000,000,000.00"), kColorTextPrimary,
              format_usd(value, buf, sizeof(buf)), 1.0F);
    if (tooltip != nullptr && ImGui::IsItemHovered())
        ImGui::SetTooltip("%s", tooltip);
}

}  // namespace

void draw_balances(PanelContext& ctx) {
    if (!ImGui::Begin(kWindowBalances) || !ctx.portfolio.account_valid) {
        if (!ctx.portfolio.account_valid)
            ImGui::TextDisabled("No account data yet.");
        ImGui::End();
        return;
    }
    // The account snapshot lands every few seconds; the position on screen is re-marked to
    // the live price so this tab and Positions never disagree at the same instant.
    const pc_account& account = ctx.portfolio.account;
    portfolio::AccountMarks marks = portfolio::account_marks(account);
    if (const portfolio::Position* held = nullptr; ctx.instrument.valid()) {
        for (uint32_t i = 0; i < ctx.portfolio.position_count; ++i) {
            held = &ctx.portfolio.positions[i];
            if (held->asset != ctx.instrument.asset)
                continue;
            const uint32_t max_leverage = lookup_asset(ctx.universe, held->asset).max_leverage;
            portfolio::apply_live_mark(marks, held->value, ctx.instrument.ctx.mark_px(),
                                       portfolio::maintenance_rate_for_max_leverage(max_leverage));
        }
    }

    // One USDC pool collateralises everything, so the total already contains the perp
    // equity: it is not a second wallet beside "Account value".
    if (ctx.portfolio.spot_valid) {
        const pc_spot& spot = ctx.portfolio.spot;
        balance_row("Total balance (USDC)", spot.total);
        balance_row("Available balance", std::max<Usd>(0, spot.total - spot.hold));
        ImGui::Spacing();
    }
    balance_row("Account value", marks.account_value);
    balance_row("Total margin used", marks.total_margin_used);
    balance_row("Total notional position", marks.total_ntl_pos);
    balance_row("Withdrawable", marks.withdrawable);

    // What can back a new position: the perp side's free cash plus USDC not deployed yet.
    // The undeployed part is taken against the snapshot's account value, because the spot
    // total is a snapshot figure too; mixing in the re-marked value would count a live gain
    // against it.
    const Usd available = portfolio::free_collateral(account.account_value, marks.withdrawable,
                                                     ctx.portfolio.spot, ctx.portfolio.spot_valid);
    balance_row("Available margin", available,
                "What can back a new position at the current price. Unrealized profit on open\n"
                "positions counts here, so this moves with every tick.");
    if (ctx.portfolio.position_count > 0) {
        // The same pool with open profit and loss taken out, all from one snapshot.
        Usd unrealized = 0, cost_basis = 0;
        for (uint32_t i = 0; i < ctx.portfolio.position_count; ++i) {
            unrealized += ctx.portfolio.positions[i].value.unrealized_pnl;
            cost_basis += portfolio::position_cost_basis(ctx.portfolio.positions[i].value);
        }
        balance_row(
            "USDC available (cash)",
            portfolio::cash_collateral(available, account.account_value, unrealized, cost_basis,
                                       ctx.portfolio.spot, ctx.portfolio.spot_valid),
            "Available margin without open profit and loss: idle USDC, plus equity\n"
            "valued at entry, minus margin already posted. Sizing off this never sizes\n"
            "off a paper gain.");
    }
    // Cross only: an isolated position's requirement is met from its own collateral.
    balance_row("Cross maintenance margin", marks.cross_maintenance);

    // No free collateral stops new positions but says nothing about safety; the cushion over
    // the maintenance requirement is what tracks liquidation.
    if (available <= 0 && ctx.portfolio.position_count > 0) {
        char buf[32];
        const Usd cushion = marks.cross_account_value - marks.cross_maintenance;
        format_usd(cushion < 0 ? -cushion : cushion, buf, sizeof(buf));
        if (cushion > 0)
            ImGui::TextColored(kColorTextMuted,
                               "No free collateral: open positions are using it all. %s above "
                               "the maintenance requirement.",
                               buf);
        else
            ImGui::TextColored(kColorAsk,
                               "Equity is %s below the maintenance requirement: the position is "
                               "at risk of liquidation.",
                               buf);
    }
    ImGui::End();
}

}  // namespace pc::ui
