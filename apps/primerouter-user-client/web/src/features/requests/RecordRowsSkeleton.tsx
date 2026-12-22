import { Skeleton } from "../../components/ui/skeleton";
import { TableCell, TableRow } from "../../components/ui/table";

type Column = { key: string; numeric?: boolean };

export function RecordRowsSkeleton({ columns, label }: { columns: Column[]; label: string }) {
  return (
    <>
      {Array.from({ length: 5 }, (_, row) => (
        <TableRow key={row} className="h-14 hover:bg-transparent">
          {columns.map(({ key, numeric }, index) => (
            <TableCell key={key} className={numeric ? "[&>div]:ml-auto" : undefined}>
              {row === 0 && index === 0 && <span role="status" className="sr-only">{label}</span>}
              {key === "request" || key === "requestId" ? (
                <Skeleton className="h-4 w-28" />
              ) : key === "actions" ? (
                <Skeleton className="h-7 w-16" />
              ) : (
                <Skeleton className={(row + index) % 2 ? "h-3 w-4/5" : "h-3 w-3/5"} />
              )}
            </TableCell>
          ))}
        </TableRow>
      ))}
    </>
  );
}
