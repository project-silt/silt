// SPDX-License-Identifier: GPL-3.0-or-later
// Silt adapters for Talisman's dashboard account list, 2026-12-01.
// The build inserts TreeAccounts and SidebarButtonBase directly from the pinned TSX.
import { createContext, Fragment, useContext } from "react"
import { createRoot } from "react-dom/client"
import type { Root } from "react-dom/client"
import type { ReactNode } from "react"
import { shortenAddress } from "silt-shorten-address"

type Profile = { type: string; address: string }
type AccountOption = { type: "account"; address: string; profile: Profile }
type Groups = { portfolio: Profile[]; watched: Profile[] }
const Selection = createContext({ selected: "", select: (_address: string) => {} })
const cn = (...values: (string | false)[]) => values.filter(Boolean).join(" ")
const CheckIcon = () => <span aria-hidden="true">✓</span>

// Silt keeps each signing identity and its linked watch identities distinct.
function AccountOption({ option }: { option: AccountOption }) {
  const { selected, select } = useContext(Selection)
  const { profile } = option
  const isSelected = selected === profile.address
  return <SidebarButtonBase
    label={<span className="option-address">{shortenAddress(profile.address, 7, 6)}</span>}
    fiat={<small>{profile.type === "watched" ? "Watch only" : profile.type}</small>}
    logo={null} right={null} isSelected={isSelected}
    title={profile.address} onClick={() => select(profile.address)}
  />
}

// The Silt catalog supplies individual accounts. The upstream branches for
// folder selection and aggregate portfolio views are never requested here.
const FolderOption = () => null
const AllAccountsOption = () => null

/* PINNED_DASHBOARD_COMPONENTS */

function AccountTree({ group, label }: { group: Profile[]; label: string }) {
  const options = group.map(profile => ({ type: "account" as const, address: profile.address, profile }))
  return <div className="account-tree" role="group" aria-label={label}><TreeAccounts options={options} /></div>
}

export function mountAccountRows(node: HTMLElement, select: (address: string) => void) {
  const root: Root = createRoot(node)
  return (groups: Groups, selected: string) => {
    root.render(<Selection.Provider value={{ selected, select }}>
      {!!groups.portfolio.length && <AccountTree group={groups.portfolio} label="Signing accounts" />}
      {!!groups.watched.length && <><h3>Followed only</h3><AccountTree group={groups.watched} label="Watched accounts" /></>}
    </Selection.Provider>)
  }
}
