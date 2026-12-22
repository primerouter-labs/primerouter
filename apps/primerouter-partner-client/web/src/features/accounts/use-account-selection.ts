import { useEffect, useMemo, useState } from "react";
import type { PartnerLlmAccountLifecycleView } from "../../api";
import {
  areAllFilteredRowsSelected,
  selectedAccountRowsForKeys,
  summarizeSelectedAccountRows
} from "../../domain/account-workbench";

export function useAccountSelection({
  accountRows,
  filteredAccountRows
}: {
  accountRows: PartnerLlmAccountLifecycleView[];
  filteredAccountRows: PartnerLlmAccountLifecycleView[];
}) {
  const [selectedLifecycleKeys, setSelectedLifecycleKeys] = useState<string[]>([]);
  const selectedLifecycleKeySet = useMemo(() => new Set(selectedLifecycleKeys), [selectedLifecycleKeys]);
  const selectedAccountRows = useMemo(
    () => selectedAccountRowsForKeys(accountRows, selectedLifecycleKeySet),
    [accountRows, selectedLifecycleKeySet]
  );
  const allFilteredSelected = useMemo(
    () => areAllFilteredRowsSelected(filteredAccountRows, selectedLifecycleKeySet),
    [filteredAccountRows, selectedLifecycleKeySet]
  );
  const selectedBulkCounts = useMemo(
    () => summarizeSelectedAccountRows(selectedAccountRows),
    [selectedAccountRows]
  );

  useEffect(() => {
    const liveKeys = new Set(accountRows.map((row) => row.lifecycleKey));
    setSelectedLifecycleKeys((current) => current.filter((key) => liveKeys.has(key)));
  }, [accountRows]);

  function toggleAccountSelection(lifecycleKey: string, selected: boolean) {
    setSelectedLifecycleKeys((current) => {
      if (selected) {
        return current.includes(lifecycleKey) ? current : [...current, lifecycleKey];
      }
      return current.filter((key) => key !== lifecycleKey);
    });
  }

  function toggleFilteredAccountSelection(selected: boolean) {
    if (!selected) {
      const visibleKeys = new Set(filteredAccountRows.map((row) => row.lifecycleKey));
      setSelectedLifecycleKeys((current) => current.filter((key) => !visibleKeys.has(key)));
      return;
    }
    setSelectedLifecycleKeys((current) => {
      const next = new Set(current);
      filteredAccountRows.forEach((row) => next.add(row.lifecycleKey));
      return Array.from(next);
    });
  }

  function clearSelection() {
    setSelectedLifecycleKeys([]);
  }

  return {
    selectedLifecycleKeySet,
    selectedAccountRows,
    allFilteredSelected,
    selectedBulkCounts,
    toggleAccountSelection,
    toggleFilteredAccountSelection,
    clearSelection
  };
}
