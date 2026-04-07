// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"flag"
	"fmt"
	"os"
	"os/exec"
	"regexp"
	"sort"
	"strconv"
	"strings"

	"github.com/evanmschultz/laslig"
	"github.com/spf13/cobra"
)

const (
	// defaultDgraphInstance is the legacy unnamed local Dgraph instance used by repo-local helpers.
	defaultDgraphInstance = "local"
)

// dgraphManagedInstancePattern validates human-provided Dgraph instance selectors.
var dgraphManagedInstancePattern = regexp.MustCompile(`^[a-z0-9][a-z0-9._-]*$`)

// dgraphListOptions captures flags for `hylla dgraph list`.
type dgraphListOptions struct{}

// dgraphStartCommandOptions captures flags for `hylla dgraph start`.
type dgraphStartCommandOptions struct {
	Name     string
	Image    string
	Volume   string
	GRPCPort int
	HTTPPort int
}

// dgraphSelectionOptions captures the shared selector for stop/destroy/logs commands.
type dgraphSelectionOptions struct {
	Name string
}

// managedDgraphInstance describes one Docker-backed Dgraph instance visible to the Hylla CLI.
type managedDgraphInstance struct {
	InstanceName  string
	ContainerName string
	VolumeName    string
	GRPCPort      int
	HTTPPort      int
	Status        string
}

// dgraphCommand builds the Dgraph operator command tree.
func (r *Runner) dgraphCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "dgraph",
		Short: "Manage local Docker-backed Dgraph instances",
		Long: `Manages local Docker-backed Dgraph instances used by Hylla.

Use this command when you need to create, inspect, stop, destroy, or tail the
logs for one named local Dgraph instance. This surface is for local operator
work only; it does not manage remote Dgraph deployments.`,
		Example: `  hylla dgraph list
  hylla dgraph start --name fantasy --grpc-port 9180 --http-port 8180
  hylla dgraph stop --name fantasy
  hylla dgraph destroy --name fantasy
  hylla dgraph logs --name fantasy`,
		GroupID: "runtime",
	}

	listCmd := &cobra.Command{
		Use:   "list",
		Short: "List known local Dgraph instances",
		Long: `Lists Docker-backed Dgraph instances that Hylla can currently discover on this machine.

Use this command before start, stop, destroy, or logs when you want to confirm
instance names, published ports, and current container state.`,
		Example:            `  hylla dgraph list`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runDgraphList(ctx, args)
		},
	}
	registerDgraphListFlags(listCmd)

	startCmd := &cobra.Command{
		Use:   "start",
		Short: "Start or create one named local Dgraph instance",
		Long: `Starts one named local Dgraph instance.

If the instance already exists, Hylla starts the existing container. If the
instance does not exist yet, Hylla creates it with the requested ports, image,
and volume settings.`,
		Example: `  hylla dgraph start --name local
  hylla dgraph start --name fantasy --grpc-port 9180 --http-port 8180
  hylla dgraph start --name go --grpc-port 9280 --http-port 8280 --image dgraph/standalone:v25.1.0`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runDgraphStartCommand(ctx, args)
		},
	}
	registerDgraphStartFlags(startCmd)

	stopCmd := &cobra.Command{
		Use:   "stop",
		Short: "Stop one named local Dgraph instance without deleting its volume",
		Long: `Stops and removes one named local Dgraph container while preserving its Docker volume.

Use this when you want to stop serving one instance but keep its data around
for a later restart.`,
		Example: `  hylla dgraph stop --name fantasy
  hylla dgraph stop --name local`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runDgraphStop(ctx, args)
		},
	}
	registerDgraphSelectionFlags(stopCmd)

	destroyCmd := &cobra.Command{
		Use:   "destroy",
		Short: "Remove one named local Dgraph instance and its data",
		Long: `Stops and removes one named local Dgraph instance, including its Docker volume.

Use this when you want to delete the instance completely instead of preserving
it for a later restart.`,
		Example: `  hylla dgraph destroy --name fantasy
  hylla dgraph destroy --name local`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runDgraphDestroy(ctx, args)
		},
	}
	registerDgraphSelectionFlags(destroyCmd)

	logsCmd := &cobra.Command{
		Use:   "logs",
		Short: "Stream Docker logs for one named local Dgraph instance",
		Long: `Streams Docker logs for one named local Dgraph instance.

Use this when you need to inspect a local Dgraph instance directly without
opening Docker Desktop.`,
		Example: `  hylla dgraph logs --name fantasy
  hylla dgraph logs --name local`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runDgraphLogs(ctx, args)
		},
	}
	registerDgraphSelectionFlags(logsCmd)

	cmd.AddCommand(listCmd, startCmd, stopCmd, destroyCmd, logsCmd)
	return cmd
}

// runDgraphList renders the known local Dgraph instances.
func (r *Runner) runDgraphList(ctx context.Context, args []string) error {
	if _, err := parseDgraphListArgs(args); err != nil {
		return err
	}
	instances, err := listManagedDgraphInstances(ctx)
	if err != nil {
		return err
	}
	return renderManagedDgraphInstances(newCLIPrinter(), instances)
}

// runDgraphStartCommand starts or creates one named local Dgraph instance.
func (r *Runner) runDgraphStartCommand(ctx context.Context, args []string) error {
	options, err := parseDgraphStartArgs(args)
	if err != nil {
		return err
	}
	instanceName, err := normalizeManagedDgraphInstanceName(options.Name)
	if err != nil {
		return err
	}
	containerName := dgraphContainerNameForInstance(instanceName)
	volumeName := strings.TrimSpace(options.Volume)
	if volumeName == "" {
		volumeName = dgraphVolumeNameForInstance(instanceName)
	}
	exists, err := dockerContainerExistsFn(ctx, containerName)
	if err != nil {
		return err
	}
	if !exists && instanceName != defaultDgraphInstance {
		if options.GRPCPort <= 0 || options.HTTPPort <= 0 {
			return fmt.Errorf("grpc-port and http-port are required when creating a new named instance; run hylla dgraph list or pass both ports explicitly")
		}
	}
	if (options.GRPCPort > 0 && options.HTTPPort <= 0) || (options.HTTPPort > 0 && options.GRPCPort <= 0) {
		return fmt.Errorf("grpc-port and http-port must be provided together")
	}
	_, err = startDgraphDockerFn(ctx, dgraphDockerOptions{
		Name:     containerName,
		Image:    strings.TrimSpace(options.Image),
		Volume:   volumeName,
		GRPCPort: options.GRPCPort,
		HTTPPort: options.HTTPPort,
	})
	if err != nil {
		return err
	}
	instance, ok, err := lookupManagedDgraphInstance(ctx, instanceName)
	if err != nil {
		return err
	}
	if !ok {
		instance = managedDgraphInstance{
			InstanceName:  instanceName,
			ContainerName: containerName,
			VolumeName:    dgraphVolumeNameForInstance(instanceName),
			GRPCPort:      options.GRPCPort,
			HTTPPort:      options.HTTPPort,
			Status:        "running",
		}
	}
	return renderManagedDgraphSummary(newCLIPrinter(), "Dgraph", "Local Dgraph ready", []laslig.Field{
		{Label: "instance", Value: instance.InstanceName, Identifier: true},
		{Label: "container", Value: instance.ContainerName, Identifier: true},
		{Label: "volume", Value: instance.VolumeName, Identifier: true},
		{Label: "grpc", Value: renderManagedDgraphPort(instance.GRPCPort)},
		{Label: "http", Value: renderManagedDgraphPort(instance.HTTPPort)},
		{Label: "status", Value: renderManagedDgraphStatus(instance.Status)},
	})
}

// runDgraphStop stops one named local Dgraph container while preserving its volume.
func (r *Runner) runDgraphStop(ctx context.Context, args []string) error {
	options, err := parseDgraphSelectionArgs("stop", args)
	if err != nil {
		return err
	}
	instanceName, err := normalizeManagedDgraphInstanceName(options.Name)
	if err != nil {
		return err
	}
	containerName := dgraphContainerNameForInstance(instanceName)
	exists, err := dockerContainerExistsFn(ctx, containerName)
	if err != nil {
		return err
	}
	if !exists {
		return renderManagedDgraphNotice(newCLIPrinter(), "Dgraph", laslig.NoticeInfoLevel, "Dgraph instance not found", fmt.Sprintf("No local Dgraph container exists for instance %q.", instanceName))
	}
	if err := runDockerFn(ctx, "rm", "-f", containerName); err != nil {
		return err
	}
	return renderManagedDgraphSummary(newCLIPrinter(), "Dgraph", "Local Dgraph stopped", []laslig.Field{
		{Label: "instance", Value: instanceName, Identifier: true},
		{Label: "container", Value: containerName, Identifier: true},
		{Label: "volume", Value: dgraphVolumeNameForInstance(instanceName), Identifier: true},
	})
}

// runDgraphDestroy removes one named local Dgraph container and its volume.
func (r *Runner) runDgraphDestroy(ctx context.Context, args []string) error {
	options, err := parseDgraphSelectionArgs("destroy", args)
	if err != nil {
		return err
	}
	instanceName, err := normalizeManagedDgraphInstanceName(options.Name)
	if err != nil {
		return err
	}
	containerName := dgraphContainerNameForInstance(instanceName)
	volumeName := dgraphVolumeNameForInstance(instanceName)
	exists, err := dockerContainerExistsFn(ctx, containerName)
	if err != nil {
		return err
	}
	if exists {
		if err := runDockerFn(ctx, "rm", "-f", containerName); err != nil {
			return err
		}
	}
	if err := runDockerFn(ctx, "volume", "rm", volumeName); err != nil {
		if !strings.Contains(strings.ToLower(err.Error()), "no such volume") {
			return err
		}
	}
	return renderManagedDgraphSummary(newCLIPrinter(), "Dgraph", "Local Dgraph destroyed", []laslig.Field{
		{Label: "instance", Value: instanceName, Identifier: true},
		{Label: "container", Value: containerName, Identifier: true},
		{Label: "volume", Value: volumeName, Identifier: true},
	})
}

// runDgraphLogs streams docker logs for one named local Dgraph instance.
func (r *Runner) runDgraphLogs(ctx context.Context, args []string) error {
	options, err := parseDgraphSelectionArgs("logs", args)
	if err != nil {
		return err
	}
	instanceName, err := normalizeManagedDgraphInstanceName(options.Name)
	if err != nil {
		return err
	}
	containerName := dgraphContainerNameForInstance(instanceName)
	exists, err := dockerContainerExistsFn(ctx, containerName)
	if err != nil {
		return err
	}
	if !exists {
		return fmt.Errorf("dgraph instance %q not found", instanceName)
	}
	printer := newCLIPrinter()
	if err := printer.Section("Dgraph"); err != nil {
		return err
	}
	if err := printer.StatusLine(laslig.StatusLine{
		Level:  laslig.NoticeInfoLevel,
		Text:   "Streaming Dgraph logs",
		Detail: instanceName,
	}); err != nil {
		return err
	}
	cmd := exec.CommandContext(ctx, "docker", "logs", "-f", containerName)
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	return cmd.Run()
}

// parseDgraphListArgs parses flags for `hylla dgraph list`.
func parseDgraphListArgs(args []string) (dgraphListOptions, error) {
	var options dgraphListOptions
	fs := flag.NewFlagSet("dgraph list", flag.ContinueOnError)
	fs.SetOutput(os.Stderr)
	if err := fs.Parse(args); err != nil {
		return dgraphListOptions{}, err
	}
	return options, nil
}

// parseDgraphStartArgs parses flags for `hylla dgraph start`.
func parseDgraphStartArgs(args []string) (dgraphStartCommandOptions, error) {
	var options dgraphStartCommandOptions
	fs := flag.NewFlagSet("dgraph start", flag.ContinueOnError)
	fs.SetOutput(os.Stderr)
	fs.StringVar(&options.Name, "name", "", "Name for the local Dgraph instance")
	fs.IntVar(&options.GRPCPort, "grpc-port", 0, "Host port mapped to container port 9080")
	fs.IntVar(&options.HTTPPort, "http-port", 0, "Host port mapped to container port 8080")
	fs.StringVar(&options.Image, "image", "", "Dgraph Docker image override")
	fs.StringVar(&options.Volume, "volume", "", "Dgraph Docker volume override")
	if err := fs.Parse(args); err != nil {
		return dgraphStartCommandOptions{}, err
	}
	if strings.TrimSpace(options.Name) == "" {
		return dgraphStartCommandOptions{}, fmt.Errorf("name is required")
	}
	return options, nil
}

// parseDgraphSelectionArgs parses flags for `hylla dgraph stop|destroy|logs`.
func parseDgraphSelectionArgs(commandName string, args []string) (dgraphSelectionOptions, error) {
	var options dgraphSelectionOptions
	fs := flag.NewFlagSet("dgraph "+commandName, flag.ContinueOnError)
	fs.SetOutput(os.Stderr)
	fs.StringVar(&options.Name, "name", "", "Name for the local Dgraph instance")
	if err := fs.Parse(args); err != nil {
		return dgraphSelectionOptions{}, err
	}
	if strings.TrimSpace(options.Name) == "" {
		return dgraphSelectionOptions{}, fmt.Errorf("name is required")
	}
	return options, nil
}

// registerDgraphListFlags registers help-only flags for `hylla dgraph list`.
func registerDgraphListFlags(_ *cobra.Command) {}

// registerDgraphStartFlags registers help-only flags for `hylla dgraph start`.
func registerDgraphStartFlags(cmd *cobra.Command) {
	cmd.Flags().String("name", "", "Name for the local Dgraph instance")
	cmd.Flags().Int("grpc-port", 0, "Host port mapped to container port 9080")
	cmd.Flags().Int("http-port", 0, "Host port mapped to container port 8080")
	cmd.Flags().String("image", "", "Dgraph Docker image override")
	cmd.Flags().String("volume", "", "Dgraph Docker volume override")
}

// registerDgraphSelectionFlags registers help-only flags for stop/destroy/logs.
func registerDgraphSelectionFlags(cmd *cobra.Command) {
	cmd.Flags().String("name", "", "Name for the local Dgraph instance")
}

// listManagedDgraphInstances discovers Hylla-managed Docker-backed Dgraph instances.
func listManagedDgraphInstances(ctx context.Context) ([]managedDgraphInstance, error) {
	statuses, err := listDgraphContainersFn(ctx)
	if err != nil {
		return nil, err
	}
	instances := make([]managedDgraphInstance, 0, len(statuses))
	for _, status := range statuses {
		instanceName, ok := dgraphInstanceNameForContainer(status.Name)
		if !ok {
			continue
		}
		instances = append(instances, managedDgraphInstance{
			InstanceName:  instanceName,
			ContainerName: strings.TrimSpace(status.Name),
			VolumeName:    dgraphVolumeNameForInstance(instanceName),
			GRPCPort:      historyPortValue(dgraphAddrFromPorts(status.Ports)),
			HTTPPort:      historyHTTPPortValue(status.Ports),
			Status:        strings.TrimSpace(status.Status),
		})
	}
	sort.Slice(instances, func(i, j int) bool {
		return instances[i].InstanceName < instances[j].InstanceName
	})
	return instances, nil
}

// lookupManagedDgraphInstance resolves one named managed instance from the live Docker list.
func lookupManagedDgraphInstance(ctx context.Context, name string) (managedDgraphInstance, bool, error) {
	instances, err := listManagedDgraphInstances(ctx)
	if err != nil {
		return managedDgraphInstance{}, false, err
	}
	for _, instance := range instances {
		if instance.InstanceName == name {
			return instance, true, nil
		}
	}
	return managedDgraphInstance{}, false, nil
}

// normalizeManagedDgraphInstanceName validates one local Dgraph instance selector.
func normalizeManagedDgraphInstanceName(name string) (string, error) {
	name = strings.ToLower(strings.TrimSpace(name))
	if name == "" {
		return "", fmt.Errorf("name is required")
	}
	if !dgraphManagedInstancePattern.MatchString(name) {
		return "", fmt.Errorf("name %q is invalid; use lowercase letters, numbers, dots, dashes, or underscores", name)
	}
	return name, nil
}

// dgraphContainerNameForInstance maps one logical instance selector to its Docker container name.
func dgraphContainerNameForInstance(name string) string {
	if strings.TrimSpace(name) == defaultDgraphInstance {
		return defaultDgraphName
	}
	return defaultDgraphName + "-" + strings.TrimSpace(name)
}

// dgraphVolumeNameForInstance maps one logical instance selector to its Docker volume name.
func dgraphVolumeNameForInstance(name string) string {
	if strings.TrimSpace(name) == defaultDgraphInstance {
		return defaultDgraphVolume(defaultDgraphName)
	}
	return "hylla-dgraph-data-" + strings.TrimSpace(name)
}

// dgraphInstanceNameForContainer maps one Docker container name back to a logical instance selector.
func dgraphInstanceNameForContainer(container string) (string, bool) {
	container = strings.TrimSpace(container)
	switch {
	case container == defaultDgraphName:
		return defaultDgraphInstance, true
	case container == "hylla-dgraph-test":
		return "", false
	case strings.HasPrefix(container, defaultDgraphName+"-"):
		return strings.TrimPrefix(container, defaultDgraphName+"-"), true
	default:
		return "", false
	}
}

// historyPortValue extracts the integer port from one localhost host:port address.
func historyPortValue(addr string) int {
	_, port, err := dgraphHostPort(addr)
	if err != nil {
		return 0
	}
	return port
}

// historyHTTPPortValue extracts the published HTTP port from raw Docker port output.
func historyHTTPPortValue(raw string) int {
	mappings, _ := parseDockerPortMappings(raw)
	value := strings.TrimSpace(mappings["8080"])
	if value == "" {
		return 0
	}
	port, err := strconv.Atoi(value)
	if err != nil {
		return 0
	}
	return port
}

// renderManagedDgraphInstances renders the local Dgraph instance table.
func renderManagedDgraphInstances(printer *laslig.Printer, instances []managedDgraphInstance) error {
	if err := printer.Section("Dgraph"); err != nil {
		return err
	}
	rows := make([][]string, 0, len(instances))
	for _, instance := range instances {
		rows = append(rows, []string{
			instance.InstanceName,
			instance.ContainerName,
			renderManagedDgraphPort(instance.GRPCPort),
			renderManagedDgraphPort(instance.HTTPPort),
			renderManagedDgraphStatus(instance.Status),
			instance.VolumeName,
		})
	}
	return printer.Table(laslig.Table{
		Title:  "Managed local Dgraph instances",
		Header: []string{"instance", "container", "grpc", "http", "status", "volume"},
		Rows:   rows,
		Empty:  "No managed local Dgraph instances found.",
	})
}

// renderManagedDgraphPort formats one published Dgraph port or a placeholder.
func renderManagedDgraphPort(port int) string {
	if port <= 0 {
		return "-"
	}
	return strconv.Itoa(port)
}

// renderManagedDgraphStatus formats one Docker status string or a placeholder.
func renderManagedDgraphStatus(status string) string {
	status = strings.TrimSpace(status)
	if status == "" {
		return "-"
	}
	return status
}

// renderManagedDgraphSummary renders one local Dgraph lifecycle summary.
func renderManagedDgraphSummary(printer *laslig.Printer, section string, title string, pairs []laslig.Field) error {
	if err := printer.Section(section); err != nil {
		return err
	}
	return printer.KV(laslig.KV{
		Title: title,
		Pairs: pairs,
	})
}

// renderManagedDgraphNotice renders one local Dgraph notice block.
func renderManagedDgraphNotice(printer *laslig.Printer, section string, level laslig.NoticeLevel, title string, body string) error {
	if err := printer.Section(section); err != nil {
		return err
	}
	return printer.Notice(laslig.Notice{
		Level: level,
		Title: title,
		Body:  body,
	})
}
