// Every writer for this (genesis, account) pending record shares the submission lock.
export async function finishTracking(db, locks, pendingKey, receiptKey, expected, receipt) {
  return locks.request(pendingKey, async () => {
    const values = await db.get([pendingKey,receiptKey]);
    const current = values[pendingKey];
    if (!current || current.tx_id !== expected.tx_id || current.extrinsic !== expected.extrinsic) {
      return {matched:false,pending:current,receipt:values[receiptKey]};
    }
    if (receipt) await db.set({[receiptKey]:receipt});
    await db.remove(pendingKey);
    return {matched:true,pending:null,receipt:receipt ?? values[receiptKey]};
  });
}
