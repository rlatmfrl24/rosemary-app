import { AppShell } from "@astryxdesign/core/AppShell";
import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import { Heading } from "@astryxdesign/core/Heading";
import { Layout, LayoutContent, LayoutHeader } from "@astryxdesign/core/Layout";
import {
	SideNav,
	SideNavItem,
	SideNavSection,
} from "@astryxdesign/core/SideNav";
import { type ReactNode, type Ref, useState } from "react";
import { type AppPage, pages } from "../app/navigation";

export default function WorkspaceShell({
	page,
	ready,
	refreshing,
	fileCount,
	onNavigate,
	onRefresh,
	contentRef,
	activity,
	children,
}: {
	page: AppPage;
	ready: boolean;
	refreshing: boolean;
	fileCount?: number;
	onNavigate: (page: AppPage) => void;
	onRefresh: () => void;
	contentRef: Ref<HTMLDivElement>;
	activity: ReactNode;
	children: ReactNode;
}) {
	const [menuOpen, setMenuOpen] = useState(false);
	const item = (id: AppPage) => (
		<SideNavItem
			key={id}
			label={pages[id]}
			isSelected={page === id}
			onClick={() => {
				setMenuOpen(false);
				onNavigate(id);
			}}
		/>
	);

	return (
		<AppShell
			className="workspace-shell"
			data-ready={ready}
			variant="section"
			height="fill"
			contentPadding={0}
			mobileNav={{
				breakpoint: "md",
				hasToggle: false,
				isOpen: menuOpen,
				onOpenChange: setMenuOpen,
			}}
			sideNav={
				<SideNav
					className="workspace-sidebar"
					aria-label="기능 메뉴"
					header={<div className="workspace-brand">Rosemary</div>}
				>
					<SideNavSection
						className="workspace-nav"
						title="작업 공간"
						isHeaderHidden
					>
						{(Object.keys(pages) as AppPage[])
							.filter((id) => id !== "settings")
							.map(item)}
					</SideNavSection>
					<SideNavSection
						className="workspace-nav workspace-nav-settings"
						title="관리"
						isHeaderHidden
					>
						{item("settings")}
					</SideNavSection>
				</SideNav>
			}
		>
			<Layout
				className="workspace-main"
				padding={0}
				header={
					<LayoutHeader padding={0}>
						<header className="workspace-header">
							<Button
								className="menu-toggle"
								size="sm"
								label="메뉴"
								aria-label="기능 메뉴 열기"
								aria-haspopup="dialog"
								aria-expanded={menuOpen}
								onClick={() => setMenuOpen(true)}
							/>
							<Heading level={1} id={`workspace-title-${page}`} tabIndex={-1}>
								{pages[page]}
							</Heading>
							{fileCount !== undefined && (
								<Badge
									className="header-count"
									label={`${fileCount.toLocaleString()}개 파일`}
								/>
							)}
							<Button
								className="workspace-refresh"
								label="새로고침"
								size="sm"
								variant="secondary"
								isDisabled={refreshing}
								onClick={onRefresh}
							/>
						</header>
						{activity}
					</LayoutHeader>
				}
				content={
					<LayoutContent
						ref={contentRef}
						label={pages[page]}
						className="workspace-content"
						data-page={page}
						aria-busy={refreshing}
					>
						{children}
					</LayoutContent>
				}
			/>
		</AppShell>
	);
}
