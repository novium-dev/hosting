"use client";

import type { MouseEvent } from "react";
import { useTranslation } from "react-i18next";

import {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationItem,
  PaginationLink,
  PaginationNext,
  PaginationPrevious,
} from "@/components/ui/pagination";
import { PAGE_SIZE } from "@/hooks/use-paged-table";

type PageSlot = number | "start-ellipsis" | "end-ellipsis";

function pageSlots(page: number, totalPages: number): PageSlot[] {
  if (totalPages <= 7) {
    return Array.from({ length: totalPages }, (_, index) => index);
  }

  const start = Math.max(1, Math.min(page - 1, totalPages - 4));
  const end = Math.min(totalPages - 2, Math.max(page + 1, 3));
  const middle = Array.from(
    { length: end - start + 1 },
    (_, index) => start + index,
  );

  return [
    0,
    ...(start > 1 ? (["start-ellipsis"] as const) : []),
    ...middle,
    ...(end < totalPages - 2 ? (["end-ellipsis"] as const) : []),
    totalPages - 1,
  ];
}

export function TablePagination({
  page,
  totalPages,
  total,
  onPageChange,
}: {
  page: number;
  totalPages: number;
  total: number;
  onPageChange: (page: number) => void;
}) {
  const { t } = useTranslation();

  if (total === 0) return null;

  const from = page * PAGE_SIZE + 1;
  const to = Math.min((page + 1) * PAGE_SIZE, total);
  const hasPrevious = page > 0;
  const hasNext = page + 1 < totalPages;

  const goTo = (target: number) => (event: MouseEvent<HTMLAnchorElement>) => {
    event.preventDefault();
    if (target !== page && target >= 0 && target < totalPages) {
      onPageChange(target);
    }
  };

  const disabledProps = (enabled: boolean) =>
    enabled
      ? {}
      : {
          "aria-disabled": true,
          tabIndex: -1,
          className: "pointer-events-none opacity-50",
        };

  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <p className="text-sm text-muted-foreground tabular-nums">
        {t("common:pagination.summary", { from, to, total })}
      </p>
      <Pagination className="mx-0 w-auto justify-end">
        <PaginationContent>
          <PaginationItem>
            <PaginationPrevious
              href="#"
              onClick={goTo(page - 1)}
              {...disabledProps(hasPrevious)}
            />
          </PaginationItem>
          {pageSlots(page, totalPages).map((slot) =>
            typeof slot === "number" ? (
              <PaginationItem key={slot}>
                <PaginationLink
                  href="#"
                  isActive={slot === page}
                  onClick={goTo(slot)}
                  className="tabular-nums"
                >
                  {slot + 1}
                </PaginationLink>
              </PaginationItem>
            ) : (
              <PaginationItem key={slot}>
                <PaginationEllipsis />
              </PaginationItem>
            ),
          )}
          <PaginationItem>
            <PaginationNext
              href="#"
              onClick={goTo(page + 1)}
              {...disabledProps(hasNext)}
            />
          </PaginationItem>
        </PaginationContent>
      </Pagination>
    </div>
  );
}
