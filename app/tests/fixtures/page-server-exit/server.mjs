import http from "node:http";

const server = http.createServer((request, response) => {
  if (request.url === "/exit") {
    response.end("closing");
    response.once("finish", () => {
      process.stderr.write("abort: controlled ");
      process.stderr.write("page-server failure\n");
      process.stderr.write(
        `${"diagnostic tail\n".repeat(2_000)}FINAL_DIAGNOSTIC\n`,
        () => process.exit(23),
      );
    });
    return;
  }
  response.end("ready");
});
server.listen(0, "127.0.0.1", () => {
  console.log(`PAGE_SERVER_PORT=${server.address().port}`);
});
